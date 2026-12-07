//! [FUSED-CANDIDATE-BUCKET-RECOVERY] Copy recovery: the pairs a
//! structural bucket's star hides ([FUSED-CANDIDATE-BUCKET-STAR]).
//!
//! The candidate generator pairs every member of a bucket with the member
//! that sorts first. When that member differs from the copies behind it,
//! the content gate drops its edges and the copies fall apart. Recovery
//! walks each incomplete shape family's same-hash members for connectivity,
//! indexing large groups (`>= PARALLEL_GROUP_MEMBERS`) under sound witness
//! keys ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]) while letting the
//! content gate itself decide every edge.

use std::{
    hash::BuildHasher,
    num::NonZeroUsize,
    sync::atomic::{AtomicUsize, Ordering},
};

use deslop_index::recovery_index::{walk_indexed_group, IndexedWalkOutcome};

use super::{
    candidates::STRUCTURAL_COPY_EVIDENCE, content_gate::GroupGate, CandidatePair, CopyProbe,
    FusedCluster, PairGate, EMBEDDING_SUPPORT_FLOOR,
};
use crate::{
    buckets::CONTENT_SUPPORT_FLOOR, content::recovery_keys::extract_recovery_group,
    fingerprint::Fingerprint,
};

#[cfg(test)]
#[path = "recovery/differential_tests.rs"]
mod differential_tests;
#[path = "recovery/large.rs"]
mod large;
#[cfg(test)]
#[path = "recovery/tests.rs"]
mod tests;
#[path = "recovery/walk.rs"]
mod walk;

use self::large::walk_large_families;

#[cfg(test)]
use self::walk::recovery_workload;
use self::walk::{
    candidate_exists, connected_hash_pairs, has_missing_pair, log_recovery_workload,
    recovery_hash_groups,
};

// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Recovery pairs always need
// content evidence; the index keys cover only the content routes.
const _: () = assert!(STRUCTURAL_COPY_EVIDENCE.1 < EMBEDDING_SUPPORT_FLOOR);

/// A connected pair already has its only edge; larger complete components
/// likewise have no missing relation for copy recovery to discover.
const MIN_RECOVERY_MEMBERS: usize = 3;
/// Fewest incomplete families per worker worth sharding recovery for
/// ([`crate::shard::worker_count`]).
const RECOVERY_SHARD_MIN_FAMILIES: NonZeroUsize = match NonZeroUsize::new(64) {
    Some(floor) => floor,
    None => NonZeroUsize::MIN,
};
/// Incomplete families per claimed chunk: one family of thousands of
/// same-hash members must not hold the stage open on one worker.
const RECOVERY_CHUNK_FAMILIES: usize = 8;
/// A pair connects two distinct member indices.
const PAIR_ENDPOINTS: usize = 2;
/// Members of one hash group from which recovery builds the witness-tied
/// index in parallel on the persistent pool before walking candidates
/// ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
const PARALLEL_GROUP_MEMBERS: usize = 256;

/// Counts the welds asked for, across every worker.
#[derive(Default)]
pub(super) struct Probed(AtomicUsize);

impl Probed {
    /// One more weld asked for.
    fn count(&self) {
        let _previous = self.0.fetch_add(1, Ordering::Relaxed);
    }

    /// Adds a batch of probes counted by an indexed walk.
    fn add(&self, delta: usize) {
        let _previous = self.0.fetch_add(delta, Ordering::Relaxed);
    }

    /// Every weld asked for so far.
    fn total(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

/// Decides whether two Merkle-equal members weld, and builds the
/// candidate they weld through when they do.
pub(crate) trait CopyWeld {
    /// The candidate for `left` and `right`, or `None` when they do not weld.
    fn weld(&mut self, left: usize, right: usize) -> Option<CandidatePair>;

    /// Walks one large hash group through [`walk_indexed_group`] with sound
    /// witness keys ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]). Required
    /// for every `CopyWeld` so large groups never fall back to pairwise probing
    /// ([DECISION-PAIRWISE-BOUND]).
    fn walk_indexed(
        &mut self,
        members: &[usize],
        parallel_extract: bool,
        existing: &[CandidatePair],
    ) -> Result<IndexedWalkOutcome<CandidatePair>, crate::CoreError>;
}

/// The scan's weld: the pair is built through the discovery guards and
/// admitted by the same content gate every candidate faces, so recovery
/// adds nothing the gate would not keep and misses nothing it would.
pub(crate) struct GatedCopyWeld<'a, S: BuildHasher, L: BuildHasher> {
    /// Builds the structural pair.
    probe: CopyProbe<'a, S>,
    /// Admits or refuses it.
    gate: PairGate<'a, L>,
    /// The corpus both read.
    fingerprints: &'a [Fingerprint],
}

impl<'a, S: BuildHasher, L: BuildHasher> GatedCopyWeld<'a, S, L> {
    /// One worker's weld over the shared corpus.
    pub(crate) fn new(
        probe: CopyProbe<'a, S>,
        gate: PairGate<'a, L>,
        fingerprints: &'a [Fingerprint],
    ) -> Self {
        Self {
            probe,
            gate,
            fingerprints,
        }
    }
}

impl<S: BuildHasher, L: BuildHasher + Sync> CopyWeld for GatedCopyWeld<'_, S, L> {
    fn weld(&mut self, left: usize, right: usize) -> Option<CandidatePair> {
        let pair = self.probe.structural_pair(left, right)?;
        self.gate.admits(&pair, self.fingerprints).then_some(pair)
    }

    fn walk_indexed(
        &mut self,
        members: &[usize],
        parallel_extract: bool,
        existing: &[CandidatePair],
    ) -> Result<IndexedWalkOutcome<CandidatePair>, crate::CoreError> {
        let shared = self.gate.shared();
        let resolved = extract_recovery_group(
            members,
            self.fingerprints,
            shared.tree_index(),
            shared.sources(),
            shared.languages(),
            CONTENT_SUPPORT_FLOOR,
            parallel_extract,
        )?;
        let mut group_gate = GroupGate::new(shared, &resolved.members);
        Ok(walk_indexed_group(
            &resolved.keys,
            |left_pos, right_pos| group_edge_exists(members, left_pos, right_pos, existing),
            |left_pos, right_pos| {
                weld_with_group_gate(
                    members,
                    left_pos,
                    right_pos,
                    &self.probe,
                    &mut group_gate,
                    self.fingerprints,
                )
            },
        ))
    }
}

/// Checks whether `(members[left_pos], members[right_pos])` is already in `existing`.
pub(super) fn group_edge_exists(
    members: &[usize],
    left_pos: usize,
    right_pos: usize,
    existing: &[CandidatePair],
) -> bool {
    members
        .get(left_pos)
        .zip(members.get(right_pos))
        .is_some_and(|(&left, &right)| candidate_exists(existing, left, right))
}

/// Evaluates one candidate pair via [`GroupGate`], aligning slot indices to `(pair.left, pair.right)`.
fn weld_with_group_gate<S: BuildHasher, L: BuildHasher>(
    members: &[usize],
    left_pos: usize,
    right_pos: usize,
    probe: &CopyProbe<'_, S>,
    group_gate: &mut GroupGate<'_, L>,
    fingerprints: &[Fingerprint],
) -> Option<CandidatePair> {
    let (&left, &right) = members.get(left_pos).zip(members.get(right_pos))?;
    let pair = probe.structural_pair(left, right)?;
    let (l_slot, r_slot) = if pair.left == left {
        (left_pos, right_pos)
    } else {
        (right_pos, left_pos)
    };
    group_gate
        .admits_at(&pair, l_slot, r_slot, fingerprints)
        .then_some(pair)
}

/// [PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY] A family's recovered pairs
/// from an earlier render, when they still hold.
pub(crate) type RecoveryReuse<'a> =
    &'a (dyn Fn(&FusedCluster) -> Option<Vec<CandidatePair>> + Sync);

/// What one recovery pass did: each incomplete family's recovered pairs,
/// by family index, in the order they joined `pairs`, and how many
/// families it walked rather than reused.
pub(crate) struct Recovery {
    /// Recovered pairs per incomplete family.
    pub(crate) by_family: Vec<(usize, Vec<CandidatePair>)>,
    /// Families walked in this pass.
    pub(crate) walked: usize,
}

/// Adds to `pairs` every same-hash pair the weld joins inside an
/// incomplete shape family; `open` yields one weld per worker.
pub(crate) fn recover_copy_pairs_reusing<W: CopyWeld + Send>(
    pairs: &mut Vec<CandidatePair>,
    families: &[FusedCluster],
    fingerprints: &[Fingerprint],
    open: &(impl Fn() -> W + Sync),
    reuse: RecoveryReuse<'_>,
) -> Result<Recovery, crate::CoreError> {
    log_recovery_workload(families, fingerprints);
    pairs.sort_unstable_by_key(|pair| (pair.left, pair.right));
    let probed = Probed::default();
    let walks = recovered_pairs(families, fingerprints, open, pairs, &probed, reuse)?;
    let walked = walks.iter().filter(|walk| walk.walked).count();
    let by_family: Vec<(usize, Vec<CandidatePair>)> = walks
        .into_iter()
        .map(|walk| (walk.family, walk.pairs))
        .collect();
    let recovered: usize = by_family.iter().map(|(_, pairs)| pairs.len()).sum();
    tracing::info!(
        recovered,
        walked,
        probed = probed.total(),
        "copy edges recovered"
    );
    pairs.extend(
        by_family
            .iter()
            .flat_map(|(_, pairs)| pairs.iter().copied()),
    );
    Ok(Recovery { by_family, walked })
}

/// A shape family with its index.
pub(super) type IndexedFamily<'a> = (usize, &'a FusedCluster);

/// One incomplete family's recovered pairs, and whether they were walked.
pub(super) struct FamilyWalk {
    /// Index of the family.
    pub(super) family: usize,
    /// Its recovered pairs.
    pub(super) pairs: Vec<CandidatePair>,
    /// Whether this pass walked it rather than reusing its pairs.
    pub(super) walked: bool,
}

/// The welded pairs of every incomplete family. Small-group families shard on
/// the persistent pool; families holding a large group (`>= PARALLEL_GROUP_MEMBERS`)
/// shard independent large groups in parallel on the pool when `>= 2` exist, or
/// parallelize key extraction inside a single large group ([PIPELINE-DETERMINISM]).
fn recovered_pairs<W: CopyWeld + Send>(
    families: &[FusedCluster],
    fingerprints: &[Fingerprint],
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
    reuse: RecoveryReuse<'_>,
) -> Result<Vec<FamilyWalk>, crate::CoreError> {
    let (large, small): (Vec<IndexedFamily<'_>>, Vec<IndexedFamily<'_>>) = families
        .iter()
        .enumerate()
        .filter(|(_, family)| has_missing_pair(family))
        .partition(|(_, family)| has_large_group(family, fingerprints));
    let small_walks = walk_small_families(&small, fingerprints, open, existing, probed, reuse)?;
    let large_walks = walk_large_families(&large, fingerprints, open, existing, probed, reuse)?;
    Ok(small_walks.into_iter().chain(large_walks).collect())
}

/// Deals families whose groups are all `< PARALLEL_GROUP_MEMBERS` across the pool.
fn walk_small_families<W: CopyWeld + Send>(
    small: &[IndexedFamily<'_>],
    fingerprints: &[Fingerprint],
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
    reuse: RecoveryReuse<'_>,
) -> Result<Vec<FamilyWalk>, crate::CoreError> {
    let workers = crate::shard::worker_count(small.len(), RECOVERY_SHARD_MIN_FAMILIES);
    let (chunks, _welds) = crate::shard::map_chunks(
        small.chunks(RECOVERY_CHUNK_FAMILIES),
        workers,
        open,
        |weld, chunk: &[IndexedFamily<'_>]| {
            chunk
                .iter()
                .map(|&(index, family)| {
                    walk_or_reuse(index, family, reuse, || {
                        Ok(family_pairs(family, fingerprints, weld, existing, probed))
                    })
                })
                .collect::<Result<Vec<FamilyWalk>, crate::CoreError>>()
        },
    )?;
    chunks
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map(|lists| lists.into_iter().flatten().collect())
}

/// `family`'s reused pairs, or its pairs walked by `walk`.
fn walk_or_reuse(
    family: usize,
    members: &FusedCluster,
    reuse: RecoveryReuse<'_>,
    walk: impl FnOnce() -> Result<Vec<CandidatePair>, crate::CoreError>,
) -> Result<FamilyWalk, crate::CoreError> {
    match reuse(members) {
        Some(pairs) => Ok(FamilyWalk {
            family,
            pairs,
            walked: false,
        }),
        None => Ok(FamilyWalk {
            family,
            pairs: walk()?,
            walked: true,
        }),
    }
}

/// Whether any hash group of `family` uses the indexed recovery path.
fn has_large_group(family: &FusedCluster, fingerprints: &[Fingerprint]) -> bool {
    recovery_hash_groups(family, fingerprints)
        .iter()
        .any(|members| members.len() >= PARALLEL_GROUP_MEMBERS)
}

/// Walks one large hash group via witness-tied index keys (`walk_indexed_group`)
/// with no quadratic fallback ([DECISION-PAIRWISE-BOUND]).
pub(super) fn indexed_group_pairs<W: CopyWeld>(
    members: &[usize],
    weld: &mut W,
    parallel_extract: bool,
    existing: &[CandidatePair],
    probed: &Probed,
) -> Result<Vec<CandidatePair>, crate::CoreError> {
    let outcome = weld.walk_indexed(members, parallel_extract, existing)?;
    probed.add(outcome.probed);
    tracing::debug!(
        members = members.len(),
        probed = outcome.probed,
        recovered = outcome.pairs.len(),
        "indexed copy group walked"
    );
    Ok(outcome.pairs)
}

/// The welded pairs of each small hash group, dealt to workers on the Step 1 pool.
pub(super) fn small_group_pairs<W: CopyWeld + Send>(
    groups: &[(usize, &[usize])],
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
) -> Result<Vec<(usize, Vec<CandidatePair>)>, crate::CoreError> {
    let workers = crate::shard::worker_count(groups.len(), RECOVERY_SHARD_MIN_FAMILIES);
    let (chunks, _welds) = crate::shard::map_chunks(
        groups.chunks(RECOVERY_CHUNK_FAMILIES),
        workers,
        open,
        |weld, chunk: &[(usize, &[usize])]| {
            chunk
                .iter()
                .map(|&(index, members)| {
                    (index, connected_hash_pairs(members, weld, existing, probed))
                })
                .collect::<Vec<(usize, Vec<CandidatePair>)>>()
        },
    )?;
    Ok(chunks.into_iter().flatten().collect())
}

/// Only equal hashes can add structural edges, so a family is walked one
/// hash group at a time.
fn family_pairs(
    family: &FusedCluster,
    fingerprints: &[Fingerprint],
    weld: &mut dyn CopyWeld,
    existing: &[CandidatePair],
    probed: &Probed,
) -> Vec<CandidatePair> {
    recovery_hash_groups(family, fingerprints)
        .iter()
        .flat_map(|members| connected_hash_pairs(members, weld, existing, probed))
        .collect()
}

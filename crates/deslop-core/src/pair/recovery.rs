//! [FUSED-CANDIDATE-BUCKET-RECOVERY] Copy recovery: the pairs a
//! structural bucket's star hides ([FUSED-CANDIDATE-BUCKET-STAR]).
//!
//! The candidate generator pairs every member of a bucket with the member
//! that sorts first. When that member differs from the copies behind it,
//! the content gate drops its edges and the copies fall apart. Recovery
//! walks each incomplete shape family's same-hash members for connectivity,
//! indexing large groups (`>= PARALLEL_GROUP_MEMBERS`) under sound witness
//! keys ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]) and reusing settled
//! edges and compact posting indices across live edits
//! ([PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY]).

use std::{
    hash::BuildHasher,
    num::NonZeroUsize,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use deslop_index::recovery_index::{walk_indexed_group, CompactRecoveryIndex, IndexedWalkOutcome};

use super::{
    candidates::STRUCTURAL_COPY_EVIDENCE, CandidatePair, CopyProbe, FusedCluster, PairGate,
    EMBEDDING_SUPPORT_FLOOR,
};
use crate::{
    buckets::CONTENT_SUPPORT_FLOOR,
    content::recovery_keys::{
        extract_incremental_recovery_keys, extract_recovery_keys_with_summary,
    },
    fingerprint::Fingerprint,
};

#[cfg(test)]
#[path = "recovery/differential_tests.rs"]
mod differential_tests;
#[path = "recovery/incremental.rs"]
mod incremental;
#[path = "recovery/large.rs"]
mod large;
#[cfg(test)]
#[path = "recovery/tests.rs"]
mod tests;
#[path = "recovery/walk.rs"]
mod walk;

#[cfg(test)]
use self::incremental::NoRecoveryCache;
pub(crate) use self::incremental::{CarriedRecoveryGroup, RecordedHashGroup, RecoveryCache};
#[cfg(test)]
use self::walk::recovery_workload;
use self::{
    incremental::{plan_group, GroupPlan},
    large::{run_large_group_tasks, PendingGroup},
    walk::{
        candidate_exists, connected_hash_pairs, connected_hash_pairs_incremental, has_missing_pair,
        log_recovery_workload, recovery_hash_groups_with_hash,
    },
};

// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Recovery pairs always need
// content evidence; the index keys cover only the content routes.
const _: () = assert!(STRUCTURAL_COPY_EVIDENCE.1 < EMBEDDING_SUPPORT_FLOOR);

/// A connected pair already has its only edge; larger complete components
/// likewise have no missing relation for copy recovery to discover.
const MIN_RECOVERY_MEMBERS: usize = 3;
/// Fewest pending small groups per worker worth sharding recovery for
/// ([`crate::shard::worker_count`]).
const RECOVERY_SHARD_MIN_GROUPS: NonZeroUsize = crate::shard::floor(64);
/// Pending small groups per claimed chunk.
const RECOVERY_CHUNK_GROUPS: usize = 8;
/// A pair connects two distinct member indices.
const PAIR_ENDPOINTS: usize = 2;
/// Members of one hash group from which recovery builds the witness-tied
/// index in parallel on the persistent pool before walking candidates
/// ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
pub(crate) const PARALLEL_GROUP_MEMBERS: usize = 256;
/// Maximum heap bytes one cached [`CompactRecoveryIndex`] may occupy
/// ([LIVE-SCHEDULER-HEAP-STEADY]).
const MAX_GROUP_INDEX_BYTES: usize = 4 * 1024 * 1024;
/// Maximum total heap bytes all cached [`CompactRecoveryIndex`] entries may
/// retain across a live session ([LIVE-SCHEDULER-HEAP-STEADY]).
pub(crate) const MAX_SESSION_INDEX_BYTES: usize = 32 * 1024 * 1024;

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

/// Output of [`CopyWeld::walk_indexed`]: emitted pairs, probe count, and
/// optional compact posting index for live-session reuse.
pub(crate) type IndexedWalkResult = (
    IndexedWalkOutcome<CandidatePair>,
    Option<Box<CompactRecoveryIndex>>,
);

/// Decides whether two Merkle-equal members weld, and builds the
/// candidate they weld through when they do.
pub(crate) trait CopyWeld {
    /// The candidate for `left` and `right`, or `None` when they do not weld.
    fn weld(&mut self, left: usize, right: usize) -> Option<CandidatePair>;

    /// Walks one large hash group through [`walk_indexed_group`] with sound
    /// witness keys ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
    fn walk_indexed(
        &mut self,
        members: &[usize],
        parallel_extract: bool,
        existing: &[CandidatePair],
        keep_index: bool,
    ) -> Result<IndexedWalkResult, crate::CoreError>;

    /// Probes only `unsettled` members against a cached [`CompactRecoveryIndex`],
    /// returning `None` when any unsettled member invalidates the cached summary.
    fn walk_incremental(
        &mut self,
        _members: &[usize],
        _settled_pairs: &[CandidatePair],
        _unsettled: &[usize],
        _index: &mut CompactRecoveryIndex,
        _existing: &[CandidatePair],
    ) -> Option<IndexedWalkOutcome<CandidatePair>> {
        None
    }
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
        keep_index: bool,
    ) -> Result<IndexedWalkResult, crate::CoreError> {
        let shared = self.gate.shared();
        let (summary, keys) = extract_recovery_keys_with_summary(
            members,
            self.fingerprints,
            shared.tree_index(),
            shared.sources(),
            shared.languages(),
            CONTENT_SUPPORT_FLOOR,
            parallel_extract,
        )?;
        let outcome = walk_indexed_group(
            &keys,
            |left_pos, right_pos| group_edge_exists(members, left_pos, right_pos, existing),
            |left_pos, right_pos| {
                let (&left, &right) = members.get(left_pos).zip(members.get(right_pos))?;
                self.weld(left, right)
            },
        );
        let compact = keep_index
            .then(|| {
                CompactRecoveryIndex::from_group(members, summary, &keys, MAX_GROUP_INDEX_BYTES)
                    .map(Box::new)
            })
            .flatten();
        Ok((outcome, compact))
    }

    fn walk_incremental(
        &mut self,
        members: &[usize],
        settled_pairs: &[CandidatePair],
        unsettled: &[usize],
        index: &mut CompactRecoveryIndex,
        existing: &[CandidatePair],
    ) -> Option<IndexedWalkOutcome<CandidatePair>> {
        let shared = self.gate.shared();
        let unsettled_keys = extract_incremental_recovery_keys(
            unsettled,
            index.summary(),
            self.fingerprints,
            shared.tree_index(),
            shared.sources(),
            shared.languages(),
            CONTENT_SUPPORT_FLOOR,
        )?;
        let settled_edges: Vec<(usize, usize)> = settled_pairs
            .iter()
            .map(|pair| (pair.left, pair.right))
            .collect();
        Some(index.probe_and_insert(
            members,
            &settled_edges,
            &unsettled_keys,
            |left, right| candidate_exists(existing, left, right),
            |left, right| self.weld(left, right),
        ))
    }
}

/// Test helper walking one large hash group through `CopyWeld::walk_indexed`.
#[cfg(test)]
pub(super) fn indexed_group_pairs<W: CopyWeld>(
    members: &[usize],
    weld: &mut W,
    parallel_extract: bool,
    existing: &[CandidatePair],
    probed: &Probed,
) -> Result<Vec<CandidatePair>, crate::CoreError> {
    let (outcome, _index) = weld.walk_indexed(members, parallel_extract, existing, false)?;
    probed.add(outcome.probed);
    Ok(outcome.pairs)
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

/// What one recovery pass did: every incomplete hash group's recorded outcome
/// for the next live pass, and how many families needed probing.
pub(crate) struct Recovery {
    /// Recovered pairs and optional compact index per incomplete hash group.
    pub(crate) by_hash_group: Vec<RecordedHashGroup>,
    /// Families walked (at least one hash group not reused verbatim) in this pass.
    pub(crate) walked: usize,
}

/// Adds to `pairs` every same-hash pair the weld joins inside an incomplete
/// shape family, reusing settled hash groups and compact indices from `cache`.
pub(crate) fn recover_copy_pairs_reusing<W: CopyWeld + Send>(
    pairs: &mut Vec<CandidatePair>,
    families: &[FusedCluster],
    fingerprints: &[Fingerprint],
    open: &(impl Fn() -> W + Sync),
    cache: &mut dyn RecoveryCache,
) -> Result<Recovery, crate::CoreError> {
    if !cache.has_carried() {
        log_recovery_workload(families, fingerprints);
    }
    pairs.sort_unstable_by_key(|pair| (pair.left, pair.right));
    let probed = Probed::default();
    let keep_indexes = cache.keep_indexes();
    let planned = plan_all_groups(families, fingerprints, cache);
    let mut results = planned.reused;
    for (slot, group) in run_small_group_tasks(planned.small, open, pairs, &probed)? {
        store_slot(&mut results, slot, group);
    }
    for (slot, group) in run_large_group_tasks(planned.large, open, pairs, &probed, keep_indexes)? {
        store_slot(&mut results, slot, group);
    }
    let by_hash_group: Vec<RecordedHashGroup> = results.into_iter().flatten().collect();
    let recovered: usize = by_hash_group.iter().map(|group| group.pairs.len()).sum();
    let index_bytes: usize = by_hash_group
        .iter()
        .filter_map(|group| group.index.as_deref().map(CompactRecoveryIndex::heap_bytes))
        .sum();
    let walked = planned.walked_families;
    tracing::info!(
        recovered,
        walked,
        probed = probed.total(),
        index_kib = index_bytes / 1024,
        "copy edges recovered"
    );
    // Exact room: doubling the carried pair list here would borrow it twice
    // over at the pass's peak ([LIVE-SCHEDULER-HEAP-PASS-PEAK]).
    pairs.reserve_exact(recovered);
    pairs.extend(
        by_hash_group
            .iter()
            .flat_map(|group| group.pairs.iter().copied()),
    );
    Ok(Recovery {
        by_hash_group,
        walked,
    })
}

/// Output of the single-threaded planning pass over all incomplete families.
struct PlannedGroups {
    /// Output slots pre-populated with exact-reused hash groups.
    reused: Vec<Option<RecordedHashGroup>>,
    /// Pending small-group tasks (`< PARALLEL_GROUP_MEMBERS`).
    small: Vec<PendingGroup>,
    /// Pending large-group tasks (`>= PARALLEL_GROUP_MEMBERS`).
    large: Vec<PendingGroup>,
    /// Families with at least one non-reused hash group.
    walked_families: usize,
}

/// Plans every hash group across all incomplete families on the main thread so
/// carried indices move into workers with zero cloning.
fn plan_all_groups(
    families: &[FusedCluster],
    fingerprints: &[Fingerprint],
    cache: &mut dyn RecoveryCache,
) -> PlannedGroups {
    let mut reused = Vec::new();
    let mut small = Vec::new();
    let mut large = Vec::new();
    let mut walked_families = 0_usize;
    for family in families.iter().filter(|family| has_missing_pair(family)) {
        let mut family_walked = false;
        for (hash, members) in recovery_hash_groups_with_hash(family, fingerprints) {
            let slot = reused.len();
            reused.push(None);
            let is_large = members.len() >= PARALLEL_GROUP_MEMBERS;
            let carried = cache.take_group(hash, &members);
            let plan = plan_group(&members, carried, is_large, &|idx| cache.is_settled(idx));
            match plan {
                GroupPlan::ExactReuse { pairs, index } => {
                    store_slot(
                        &mut reused,
                        slot,
                        RecordedHashGroup {
                            hash,
                            members,
                            pairs,
                            index,
                        },
                    );
                }
                GroupPlan::Incremental(inc) if inc.unsettled.is_empty() => {
                    store_slot(
                        &mut reused,
                        slot,
                        RecordedHashGroup {
                            hash,
                            members,
                            pairs: inc.settled_pairs,
                            index: inc.index,
                        },
                    );
                }
                other => {
                    family_walked = true;
                    let task = PendingGroup {
                        slot,
                        hash,
                        members,
                        plan: other,
                    };
                    if is_large {
                        large.push(task);
                    } else {
                        small.push(task);
                    }
                }
            }
        }
        if family_walked {
            walked_families = walked_families.saturating_add(1);
        }
    }
    PlannedGroups {
        reused,
        small,
        large,
        walked_families,
    }
}

/// Stores `group` into `results[slot]`.
fn store_slot(results: &mut [Option<RecordedHashGroup>], slot: usize, group: RecordedHashGroup) {
    if let Some(entry) = results.get_mut(slot) {
        *entry = Some(group);
    }
}

/// Runs all pending small-group tasks across the Step 1 worker pool.
fn run_small_group_tasks<W: CopyWeld + Send>(
    tasks: Vec<PendingGroup>,
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
) -> Result<Vec<(usize, RecordedHashGroup)>, crate::CoreError> {
    if tasks.is_empty() {
        return Ok(Vec::new());
    }
    let workers = crate::shard::worker_count(tasks.len(), RECOVERY_SHARD_MIN_GROUPS);
    let cells: Vec<Mutex<Option<PendingGroup>>> = tasks
        .into_iter()
        .map(|task| Mutex::new(Some(task)))
        .collect();
    let (chunks, _welds) = crate::shard::map_chunks(
        cells.chunks(RECOVERY_CHUNK_GROUPS),
        workers,
        open,
        |weld, chunk: &[Mutex<Option<PendingGroup>>]| {
            chunk
                .iter()
                .filter_map(|cell| cell.lock().ok().and_then(|mut guard| guard.take()))
                .map(|task| run_one_small_task(task, weld, existing, probed))
                .collect::<Vec<_>>()
        },
    )?;
    Ok(chunks.into_iter().flatten().collect())
}

/// Executes one small-group task (incremental or full sequential walk).
fn run_one_small_task<W: CopyWeld>(
    task: PendingGroup,
    weld: &mut W,
    existing: &[CandidatePair],
    probed: &Probed,
) -> (usize, RecordedHashGroup) {
    let PendingGroup {
        slot,
        hash,
        members,
        plan,
    } = task;
    let pairs = match plan {
        GroupPlan::Incremental(inc) => connected_hash_pairs_incremental(
            &members,
            inc.settled_pairs,
            &inc.unsettled,
            weld,
            existing,
            probed,
        ),
        GroupPlan::FullWalk | GroupPlan::ExactReuse { .. } => {
            connected_hash_pairs(&members, weld, existing, probed)
        }
    };
    (
        slot,
        RecordedHashGroup {
            hash,
            members,
            pairs,
            index: None,
        },
    )
}

//! Parallel large-family scheduling for indexed copy recovery
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND], [PIPELINE-DETERMINISM]).

use std::num::NonZeroUsize;

use super::{
    indexed_group_pairs, small_group_pairs, walk::recovery_hash_groups, CopyWeld, FamilyWalk,
    IndexedFamily, Probed, RecoveryReuse, PARALLEL_GROUP_MEMBERS,
};
use crate::{fingerprint::Fingerprint, pair::CandidatePair};

/// One non-reused large family with its output slot, family index, and hash groups.
type PendingFamily = (usize, usize, Vec<Vec<usize>>);
/// One large-group task `(pending_idx, group_idx, members)`.
type LargeGroupTask<'a> = (usize, usize, &'a [usize]);

/// Walks every incomplete family holding a large hash group, running independent
/// large groups in parallel across the Step 1 pool when `>= 2` need walking.
pub(super) fn walk_large_families<W: CopyWeld + Send>(
    large: &[IndexedFamily<'_>],
    fingerprints: &[Fingerprint],
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
    reuse: RecoveryReuse<'_>,
) -> Result<Vec<FamilyWalk>, crate::CoreError> {
    let mut walks: Vec<Option<FamilyWalk>> = (0..large.len()).map(|_| None).collect();
    let pending = partition_reused(large, fingerprints, reuse, &mut walks);
    let mut by_family = init_group_slots(&pending);
    let large_tasks = collect_small_and_large(&pending, open, existing, probed, &mut by_family)?;
    run_large_group_tasks(&large_tasks, open, existing, probed, &mut by_family)?;
    store_walked_families(&pending, by_family, &mut walks);
    Ok(walks.into_iter().flatten().collect())
}

/// Fills reused family slots directly and returns non-reused families with their groups.
fn partition_reused(
    large: &[IndexedFamily<'_>],
    fingerprints: &[Fingerprint],
    reuse: RecoveryReuse<'_>,
    walks: &mut [Option<FamilyWalk>],
) -> Vec<PendingFamily> {
    let mut pending = Vec::new();
    for (slot, &(index, family)) in large.iter().enumerate() {
        if let Some(pairs) = reuse(family) {
            if let Some(out) = walks.get_mut(slot) {
                *out = Some(FamilyWalk {
                    family: index,
                    pairs,
                    walked: false,
                });
            }
        } else {
            pending.push((slot, index, recovery_hash_groups(family, fingerprints)));
        }
    }
    pending
}

/// Allocates one output `Vec<CandidatePair>` per hash group of each pending family.
fn init_group_slots(pending: &[PendingFamily]) -> Vec<Vec<Vec<CandidatePair>>> {
    pending
        .iter()
        .map(|(_, _, groups)| vec![Vec::new(); groups.len()])
        .collect()
}

/// Runs small groups of pending families on the pool and collects large-group tasks.
fn collect_small_and_large<'a, W: CopyWeld + Send>(
    pending: &'a [PendingFamily],
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
    by_family: &mut [Vec<Vec<CandidatePair>>],
) -> Result<Vec<LargeGroupTask<'a>>, crate::CoreError> {
    let mut large_tasks = Vec::new();
    for (p_idx, (_, _, groups)) in pending.iter().enumerate() {
        let small: Vec<(usize, &[usize])> = groups
            .iter()
            .enumerate()
            .filter(|(_, members)| members.len() < PARALLEL_GROUP_MEMBERS)
            .map(|(g_idx, members)| (g_idx, members.as_slice()))
            .collect();
        for (g_idx, pairs) in small_group_pairs(&small, open, existing, probed)? {
            store_group_pairs(by_family, p_idx, g_idx, pairs);
        }
        large_tasks.extend(
            groups
                .iter()
                .enumerate()
                .filter(|(_, members)| members.len() >= PARALLEL_GROUP_MEMBERS)
                .map(|(g_idx, members)| (p_idx, g_idx, members.as_slice())),
        );
    }
    Ok(large_tasks)
}

/// Runs all large-group indexed walks: parallel across groups when `>= 2` exist,
/// or parallel member resolution inside a single large group.
fn run_large_group_tasks<W: CopyWeld + Send>(
    tasks: &[LargeGroupTask<'_>],
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
    by_family: &mut [Vec<Vec<CandidatePair>>],
) -> Result<(), crate::CoreError> {
    if let &[(p_idx, g_idx, members)] = tasks {
        let mut weld = open();
        let pairs = indexed_group_pairs(members, &mut weld, true, existing, probed)?;
        store_group_pairs(by_family, p_idx, g_idx, pairs);
        return Ok(());
    }
    if tasks.is_empty() {
        return Ok(());
    }
    shard_large_group_tasks(tasks, open, existing, probed, by_family)
}

/// Shards `>= 2` independent large groups across Step 1 pool workers.
fn shard_large_group_tasks<W: CopyWeld + Send>(
    tasks: &[LargeGroupTask<'_>],
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
    by_family: &mut [Vec<Vec<CandidatePair>>],
) -> Result<(), crate::CoreError> {
    let workers = crate::shard::worker_count(tasks.len(), NonZeroUsize::MIN);
    let (chunks, _welds) = crate::shard::map_chunks(
        tasks.chunks(1),
        workers,
        open,
        |weld, chunk: &[LargeGroupTask<'_>]| {
            chunk
                .iter()
                .map(|&(p_idx, g_idx, members)| {
                    indexed_group_pairs(members, weld, false, existing, probed)
                        .map(|pairs| (p_idx, g_idx, pairs))
                })
                .collect::<Result<Vec<_>, _>>()
        },
    )?;
    for chunk in chunks {
        for (p_idx, g_idx, pairs) in chunk? {
            store_group_pairs(by_family, p_idx, g_idx, pairs);
        }
    }
    Ok(())
}

/// Writes `pairs` into `by_family[p_idx][g_idx]`.
fn store_group_pairs(
    by_family: &mut [Vec<Vec<CandidatePair>>],
    p_idx: usize,
    g_idx: usize,
    pairs: Vec<CandidatePair>,
) {
    if let Some(slot) = by_family.get_mut(p_idx).and_then(|f| f.get_mut(g_idx)) {
        *slot = pairs;
    }
}

/// Flattens each pending family's ordered group pairs into `walks`.
fn store_walked_families(
    pending: &[PendingFamily],
    by_family: Vec<Vec<Vec<CandidatePair>>>,
    walks: &mut [Option<FamilyWalk>],
) {
    for ((slot, index, _), groups) in pending.iter().zip(by_family) {
        if let Some(out) = walks.get_mut(*slot) {
            *out = Some(FamilyWalk {
                family: *index,
                // One exact allocation ([LIVE-SCHEDULER-HEAP-PASS-PEAK]).
                pairs: groups.concat(),
                walked: true,
            });
        }
    }
}

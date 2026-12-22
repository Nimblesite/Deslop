//! Parallel scheduling for pending large-group copy recovery tasks
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND], [PIPELINE-DETERMINISM]).

use std::{num::NonZeroUsize, sync::Mutex};

use deslop_index::recovery_index::CompactRecoveryIndex;

use super::{
    incremental::{GroupPlan, RecordedHashGroup},
    CopyWeld, Probed,
};
use crate::pair::CandidatePair;

/// One pending hash group waiting to run on a worker or inline.
pub(super) struct PendingGroup {
    /// Deterministic output slot matching input family + hash-group order.
    pub(super) slot: usize,
    /// Shared 32-byte AST hash of every member in `members`.
    pub(super) hash: [u8; 32],
    /// Sorted corpus fingerprint indices of this hash group.
    pub(super) members: Vec<usize>,
    /// Execution plan (incremental update or full walk).
    pub(super) plan: GroupPlan,
}

/// Runs every pending large-group task: inline with parallel key extraction
/// when only one exists, or sharded across the Step 1 pool when `>= 2` exist.
pub(super) fn run_large_group_tasks<W: CopyWeld + Send>(
    tasks: Vec<PendingGroup>,
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
    keep_indexes: bool,
) -> Result<Vec<(usize, RecordedHashGroup)>, crate::CoreError> {
    if tasks.is_empty() {
        return Ok(Vec::new());
    }
    if tasks.len() == 1 {
        let Some(task) = tasks.into_iter().next() else {
            return Ok(Vec::new());
        };
        let mut weld = open();
        return Ok(vec![run_one_large_task(
            task,
            &mut weld,
            true,
            existing,
            probed,
            keep_indexes,
        )?]);
    }
    shard_large_tasks(tasks, open, existing, probed, keep_indexes)
}

/// Shards owned `tasks` across Step 1 pool workers in chunks of `chunk_size`,
/// moving each task into its worker without cloning.
pub(super) fn map_owned_tasks<W, T, R>(
    tasks: Vec<T>,
    chunk_size: usize,
    min_per_worker: NonZeroUsize,
    open: &(impl Fn() -> W + Sync),
    work: &(impl Fn(&mut W, T) -> Result<R, crate::CoreError> + Sync),
) -> Result<Vec<R>, crate::CoreError>
where
    W: Send,
    T: Send,
    R: Send,
{
    if tasks.is_empty() {
        return Ok(Vec::new());
    }
    let workers = crate::shard::worker_count(tasks.len(), min_per_worker);
    let cells: Vec<Mutex<Option<T>>> = tasks
        .into_iter()
        .map(|task| Mutex::new(Some(task)))
        .collect();
    let (chunks, _welds) = crate::shard::map_chunks(
        cells.chunks(chunk_size.max(1)),
        workers,
        open,
        |weld, chunk: &[Mutex<Option<T>>]| {
            chunk
                .iter()
                .filter_map(|cell| cell.lock().ok().and_then(|mut guard| guard.take()))
                .map(|task| work(weld, task))
                .collect::<Result<Vec<_>, _>>()
        },
    )?;
    chunks
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map(|lists| lists.into_iter().flatten().collect())
}

/// Shards `>= 2` independent large-group tasks across Step 1 pool workers,
/// moving each task's carried index into its worker without cloning.
fn shard_large_tasks<W: CopyWeld + Send>(
    tasks: Vec<PendingGroup>,
    open: &(impl Fn() -> W + Sync),
    existing: &[CandidatePair],
    probed: &Probed,
    keep_indexes: bool,
) -> Result<Vec<(usize, RecordedHashGroup)>, crate::CoreError> {
    map_owned_tasks(tasks, 1, NonZeroUsize::MIN, open, &|weld, task| {
        run_one_large_task(task, weld, false, existing, probed, keep_indexes)
    })
}

/// Executes one large-group task: tries incremental probing against its cached
/// index first and falls back to a full indexed walk if the summary changed.
fn run_one_large_task<W: CopyWeld>(
    task: PendingGroup,
    weld: &mut W,
    parallel_extract: bool,
    existing: &[CandidatePair],
    probed: &Probed,
    keep_indexes: bool,
) -> Result<(usize, RecordedHashGroup), crate::CoreError> {
    let PendingGroup {
        slot,
        hash,
        members,
        plan,
    } = task;
    if let GroupPlan::Incremental(mut inc) = plan {
        if let Some(mut index) = inc.index {
            if let Some(outcome) = weld.walk_incremental(
                &members,
                &inc.settled_pairs,
                &inc.unsettled,
                &mut index,
                existing,
            ) {
                probed.add(outcome.probed);
                tracing::debug!(
                    members = members.len(),
                    unsettled = inc.unsettled.len(),
                    probed = outcome.probed,
                    added = outcome.pairs.len(),
                    "incremental copy group walked"
                );
                inc.settled_pairs.extend(outcome.pairs);
                let kept_index: Option<Box<CompactRecoveryIndex>> = keep_indexes.then_some(index);
                return Ok((
                    slot,
                    RecordedHashGroup {
                        hash,
                        members,
                        pairs: inc.settled_pairs,
                        index: kept_index,
                    },
                ));
            }
        }
    }
    let (outcome, index) = weld.walk_indexed(&members, parallel_extract, existing, keep_indexes)?;
    probed.add(outcome.probed);
    tracing::debug!(
        members = members.len(),
        probed = outcome.probed,
        recovered = outcome.pairs.len(),
        "indexed copy group walked"
    );
    Ok((
        slot,
        RecordedHashGroup {
            hash,
            members,
            pairs: outcome.pairs,
            index,
        },
    ))
}

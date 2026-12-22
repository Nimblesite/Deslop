//! [PERF-FLUTTER-TODO-PAIRS] Dynamic chunk hand-out for the sharded
//! pipeline stages.
//!
//! The rescue measurement and the cluster signal build both split a
//! long list across worker threads, and both used to cut it into one
//! contiguous chunk per worker. That is only balanced when every item
//! costs the same, and neither stage's items do: a rescue measurement
//! is a tree edit distance whose cost grows with endpoint size, and a
//! cluster's signal build is quadratic in its member count, so one
//! 877-member scaffold cluster outweighs thousands of ordinary ones.
//! Cutting a *sorted* list into contiguous blocks then lands the
//! expensive neighbours in the same block: measured on the Flutter
//! framework slice, the slowest rescue shard ran 20.8 s against a
//! 5.9 s balanced ideal, and the slowest signal shard 13.6 s against
//! 3.9 s — the other workers sat idle for most of both stages.
//!
//! Handing out many small chunks on demand fixes the balance without
//! touching what is computed. Every item is still processed exactly
//! once, by exactly one worker, and the results are reassembled in
//! chunk order, so the output is the same byte stream whatever order
//! the workers happen to claim their chunks in ([PIPELINE-DETERMINISM]).
//!
//! Each worker keeps one long-lived `state` value across every chunk it
//! claims. Both callers pay a real setup cost per state — an
//! [`crate::overlap::OverlapMeasurer`] carries the memos that stop a
//! repeated alignment being recomputed — so building one per *chunk*
//! would trade the balance win straight back for lost reuse.

use std::{
    num::NonZeroUsize,
    sync::{Mutex, PoisonError},
};

use deslop_index::shard_order::{order_chunk_results, order_worker_outcomes, Claimed};

/// A stage's sharding floor as a constant. [`NonZeroUsize::new`] hands
/// back an `Option`, and a `const` cannot `?` it, so every stage would
/// otherwise spell the same four-line `match`; a literal zero settles on
/// the smallest floor rather than failing the build.
pub(crate) const fn floor(min_per_worker: usize) -> NonZeroUsize {
    match NonZeroUsize::new(min_per_worker) {
        Some(floor) => floor,
        None => NonZeroUsize::MIN,
    }
}

/// How many worker threads a sharded stage runs for `items` units of
/// work, given the fewest units that make a worker worth spawning.
///
/// Below `min_per_worker` the thread spawn — and, where a worker owns a
/// cache, its cold start — costs more than the work itself, so the
/// stage stays on the calling thread. Above it the count is capped so
/// every worker still carries a full share rather than racing for
/// scraps. Both sharded stages ask the same question and only differ in
/// where their floor sits, so the answer lives here once: a second copy
/// drifts, and a stage that silently stops sharding is invisible in the
/// output it produces.
///
/// The floor is a [`NonZeroUsize`] so "how many full shares fit" is a
/// total question. A zero floor has no answer — every population would
/// hold infinitely many shares — and a caller that reached here with
/// one would otherwise have been quietly demoted to a single worker,
/// which is exactly the silent de-sharding this function exists to make
/// impossible.
pub(crate) fn worker_count(items: usize, min_per_worker: NonZeroUsize) -> usize {
    let workers = if items < min_per_worker.get() {
        1
    } else {
        crate::state::worker_budget()
            .min(items / min_per_worker)
            .max(1)
    };
    tracing::debug!(items, workers, "shard_workers");
    workers
}

/// The per-chunk results in input order, paired with each worker's
/// final state in worker order. Both sequences are independent of the
/// order the workers happened to finish in.
type Sharded<R, S> = (Vec<R>, Vec<S>);

/// Runs `work` over `chunks` on `workers` threads, handing each worker
/// the next unclaimed chunk as it frees up.
///
/// `init` builds one state per worker, reused across every chunk that
/// worker claims and returned in spawn order for the caller to merge.
pub(crate) fn map_chunks<C, R, S>(
    chunks: impl Iterator<Item = C> + Send,
    workers: usize,
    init: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, C) -> R + Sync,
) -> Result<Sharded<R, S>, crate::CoreError>
where
    C: Send,
    R: Send,
    S: Send,
{
    let queue = Mutex::new(chunks.enumerate());
    let (claimed, states) = join_workers(&queue, workers, &init, &work)?;
    Ok((order_chunk_results(claimed), states))
}

/// Stores each claimed `(position, value)` at its slot; a position past
/// the end of `slots` is dropped rather than misaligning the rest.
pub(crate) fn fill_slots<T>(
    slots: &mut [Option<T>],
    claimed: impl IntoIterator<Item = (usize, T)>,
) {
    for (position, value) in claimed {
        if let Some(slot) = slots.get_mut(position) {
            *slot = Some(value);
        }
    }
}

/// Dispatches `workers` drains over `queue` on the persistent pool
/// ([PIPELINE-SHARD-PERSISTENT-POOL]) and collects every worker's
/// positioned chunk results and final state in spawn order. When
/// `workers <= 1`, drains inline on the calling thread with zero thread
/// spawns.
///
/// A panicking worker is re-raised on the caller by `rayon::ThreadPool::scope`
/// rather than swallowed.
fn join_workers<C, R, S>(
    queue: &Mutex<impl Iterator<Item = (usize, C)> + Send>,
    workers: usize,
    init: &(impl Fn() -> S + Sync),
    work: &(impl Fn(&mut S, C) -> R + Sync),
) -> Result<Claimed<R, S>, crate::CoreError>
where
    C: Send,
    R: Send,
    S: Send,
{
    let count = workers.max(1);
    if count <= 1 {
        let (done, state) = drain(queue, init, work);
        return Ok((done, vec![state]));
    }
    let pool = crate::state::worker_pool()?;
    Ok(run_on_pool(pool, queue, count, init, work))
}

/// Runs `count` drains concurrently on `pool` and gathers their outputs
/// in worker spawn order independent of completion timing.
fn run_on_pool<C, R, S>(
    pool: &rayon::ThreadPool,
    queue: &Mutex<impl Iterator<Item = (usize, C)> + Send>,
    count: usize,
    init: &(impl Fn() -> S + Sync),
    work: &(impl Fn(&mut S, C) -> R + Sync),
) -> Claimed<R, S>
where
    C: Send,
    R: Send,
    S: Send,
{
    let outcomes = Mutex::new(Vec::with_capacity(count));
    let outcomes_ref = &outcomes;
    pool.scope(|scope| {
        for slot in 0..count {
            scope.spawn(move |_| {
                let (done, state) = drain(queue, init, work);
                outcomes_ref
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((slot, done, state));
            });
        }
    });
    order_worker_outcomes(
        outcomes
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner),
    )
}

/// One worker's loop: build its state, then claim and run chunks until
/// the queue is empty.
fn drain<C, R, S>(
    queue: &Mutex<impl Iterator<Item = (usize, C)> + Send>,
    init: &(impl Fn() -> S + Sync),
    work: &(impl Fn(&mut S, C) -> R + Sync),
) -> (Vec<(usize, R)>, S) {
    let mut state = init();
    let mut done = Vec::new();
    while let Some((position, chunk)) = claim(queue) {
        done.push((position, work(&mut state, chunk)));
    }
    (done, state)
}

/// Pops the next chunk off the shared queue.
///
/// A poisoned lock is recovered rather than propagated here: the only
/// way to poison it is a panic inside this function, and the panic that
/// caused it already travels to the caller through the join above.
fn claim<C>(queue: &Mutex<impl Iterator<Item = (usize, C)> + Send>) -> Option<(usize, C)> {
    let mut guard = match queue.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    guard.next()
}

#[cfg(test)]
mod tests;

//! [PERF-FLUTTER-TODO-PAIRS] — what the dynamic hand-out must preserve:
//! input order, worker spawn order, exactly-once processing, and a loud panic.

use deslop_index::shard_order::{order_chunk_results, order_worker_outcomes};

use super::map_chunks;

/// Workers used by the ordering pins — more than one, so the hand-out
/// is genuinely concurrent, and enough that a finish-order result would
/// diverge from an input-order one.
const TEST_WORKERS: usize = 8;

/// A population large enough that uneven chunk costs reorder completion.
const ITEMS: usize = 512;

/// Items per chunk for the ordering pins.
const CHUNK: usize = 8;

/// Deterministic work iterations on the first chunk so later chunks finish
/// first without sleeps or blocking barriers (which could deadlock on a
/// 1-thread pool).
const SLOW_CHUNK_WORK: usize = 50_000;

/// Results come back in chunk order even when the cheap chunks finish
/// long before the expensive ones — the property the merge relies on to
/// keep the report a stable byte stream ([PIPELINE-DETERMINISM]). The
/// reassembly functions alone are pinned by
/// [`worker_states_follow_spawn_order_not_finish_order`] and Kani
/// `map_chunks_preserves_order`; this test drives the real hand-out.
#[test]
fn results_arrive_in_input_order_not_completion_order() -> Result<(), crate::CoreError> {
    let items: Vec<usize> = (0..ITEMS).collect();
    let (folded, _states) = map_chunks(
        items.chunks(CHUNK),
        TEST_WORKERS,
        || (),
        |(), chunk| {
            if chunk.first() == Some(&0) {
                let spun = (0..SLOW_CHUNK_WORK).fold(0_usize, usize::wrapping_add);
                let _ = std::hint::black_box(spun);
            }
            chunk.to_vec()
        },
    )?;
    let flattened: Vec<usize> = folded.into_iter().flatten().collect();
    assert_eq!(
        flattened, items,
        "chunk results must reassemble into the input sequence"
    );
    Ok(())
}

/// Every item is handed to exactly one worker: none dropped, none run
/// twice. A dropped chunk is a silent false negative; a repeated one
/// double-counts its measurements.
#[test]
fn every_item_is_processed_exactly_once() -> Result<(), crate::CoreError> {
    let items: Vec<usize> = (0..ITEMS).collect();
    let (seen, states) = map_chunks(
        items.chunks(CHUNK),
        TEST_WORKERS,
        || (),
        |(), chunk| chunk.to_vec(),
    )?;
    assert_eq!(
        states.len(),
        TEST_WORKERS,
        "every worker must return its state for the caller to merge"
    );
    let mut flattened: Vec<usize> = seen.into_iter().flatten().collect();
    let total = flattened.len();
    flattened.sort_unstable();
    flattened.dedup();
    assert_eq!(total, ITEMS, "every item must be processed exactly once");
    assert_eq!(flattened.len(), ITEMS, "no item may be processed twice");
    Ok(())
}

/// A single worker still drains the whole queue — the degenerate path
/// the small-population callers take.
#[test]
fn one_worker_still_drains_every_chunk() -> Result<(), crate::CoreError> {
    let items: Vec<usize> = (0..ITEMS).collect();
    let (folded, _states) = map_chunks(
        items.chunks(CHUNK),
        1,
        || (),
        |(), chunk: &[usize]| chunk.len(),
    )?;
    assert_eq!(
        folded.iter().sum::<usize>(),
        ITEMS,
        "a single worker must still cover the whole population"
    );
    assert_eq!(
        folded.len(),
        ITEMS / CHUNK,
        "every chunk must produce exactly one result"
    );
    Ok(())
}

/// A panicking worker poisons the whole run rather than returning the
/// surviving chunks: an incomplete analysis must never render as a
/// complete one.
#[test]
fn a_panicked_worker_poisons_the_whole_run() {
    let items: Vec<usize> = (0..ITEMS).collect();
    let result = std::panic::catch_unwind(|| {
        map_chunks(
            items.chunks(CHUNK),
            TEST_WORKERS,
            || (),
            |(), chunk: &[usize]| {
                // The codebase's sanctioned deliberate-panic spelling:
                // an assert that can never hold.
                assert_ne!(
                    chunk.first().copied(),
                    Some(0),
                    "poison the chunk on purpose"
                );
                chunk.len()
            },
        )
    });
    assert!(
        result.is_err(),
        "a panicked worker's payload must propagate — a swallowed join \
         would report a partial scan as complete"
    );
}

/// Worker outcomes completing in reverse or scrambled order still assemble
/// worker states in spawn order and chunk results in input order
/// ([PIPELINE-DETERMINISM]).
#[test]
fn worker_states_follow_spawn_order_not_finish_order() {
    let scrambled = vec![
        (2_usize, vec![(3_usize, 30_usize)], "worker-2"),
        (
            0_usize,
            vec![(1_usize, 10_usize), (0_usize, 0_usize)],
            "worker-0",
        ),
        (1_usize, vec![(2_usize, 20_usize)], "worker-1"),
    ];
    let (claimed, states) = order_worker_outcomes(scrambled);
    let ordered = order_chunk_results(claimed);
    assert_eq!(states, vec!["worker-0", "worker-1", "worker-2"]);
    assert_eq!(ordered, vec![0, 10, 20, 30]);
}

/// Rounds run to prove repeated `map_chunks` calls never spawn fresh OS threads.
const REUSE_ROUNDS: usize = 50;

/// [PIPELINE-SHARD-PERSISTENT-POOL] Repeated sharded calls reuse the
/// process-wide persistent pool without spawning additional OS threads.
#[test]
fn repeated_map_chunks_reuses_persistent_pool_threads() -> Result<(), crate::CoreError> {
    let items: Vec<usize> = (0..ITEMS).collect();
    let _warm = map_chunks(items.chunks(CHUNK), TEST_WORKERS, || (), |(), c| c.len())?;
    let after_warm = crate::state::threads_spawned();
    assert!(
        after_warm > 0 && after_warm <= crate::state::worker_budget(),
        "pool should spawn at most worker_budget threads (spawned={after_warm})"
    );
    for _ in 0..REUSE_ROUNDS {
        let (counts, states) =
            map_chunks(items.chunks(CHUNK), TEST_WORKERS, || (), |(), c| c.len())?;
        assert_eq!(counts.iter().sum::<usize>(), ITEMS);
        assert_eq!(states.len(), TEST_WORKERS);
    }
    assert_eq!(
        crate::state::threads_spawned(),
        after_warm,
        "repeated map_chunks rounds must not spawn fresh OS threads"
    );
    Ok(())
}

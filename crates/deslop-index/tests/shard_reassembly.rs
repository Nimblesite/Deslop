//! [PIPELINE-DETERMINISM] Check public reassembly across worker schedules.

use deslop_index::shard_order::{order_chunk_results, order_worker_outcomes};

const WORKERS: usize = 3;
const CHUNKS: usize = 4;

fn permutations(items: &[usize]) -> Vec<Vec<usize>> {
    if items.is_empty() {
        return vec![Vec::new()];
    }
    let mut result = Vec::new();
    for &first in items {
        let rest: Vec<_> = items
            .iter()
            .copied()
            .filter(|&item| item != first)
            .collect();
        for tail in permutations(&rest) {
            result.push(std::iter::once(first).chain(tail).collect());
        }
    }
    result
}

fn assignments(chunk_count: usize) -> Vec<Vec<usize>> {
    (0..chunk_count).fold(vec![Vec::new()], |prefixes, _| {
        prefixes
            .into_iter()
            .flat_map(|prefix| {
                (0..WORKERS).map(move |owner| prefix.iter().copied().chain([owner]).collect())
            })
            .collect()
    })
}

fn check_schedule(workers: &[usize], chunks: &[usize], assignment: &[usize]) {
    let outcomes = workers.iter().map(|&slot| {
        let claimed = chunks
            .iter()
            .copied()
            .filter(|&pos| assignment.get(pos) == Some(&slot));
        (
            slot,
            claimed.map(|pos| (pos, format!("chunk-{pos}"))).collect(),
            format!("worker-{slot}"),
        )
    });
    let (claimed, states) = order_worker_outcomes(outcomes.collect());
    let expected_states: Vec<_> = (0..WORKERS).map(|slot| format!("worker-{slot}")).collect();
    let expected_chunks: Vec<_> = (0..chunks.len())
        .map(|pos| format!("chunk-{pos}"))
        .collect();
    assert_eq!(
        states, expected_states,
        "worker completion order {workers:?}"
    );
    assert_eq!(
        order_chunk_results(claimed),
        expected_chunks,
        "chunks {chunks:?}, assignment {assignment:?}"
    );
}

#[test]
fn every_worker_assignment_and_completion_order_restores_all_payloads() {
    let worker_orders = permutations(&(0..WORKERS).collect::<Vec<_>>());
    for chunk_count in 0..=CHUNKS {
        let chunks = (0..chunk_count).collect::<Vec<_>>();
        let assignments = assignments(chunk_count);
        for chunk_order in permutations(&chunks) {
            for worker_order in &worker_orders {
                for assignment in &assignments {
                    check_schedule(worker_order, &chunk_order, assignment);
                }
            }
        }
    }
}

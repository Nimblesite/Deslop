//! Deterministic spawn-slot and chunk-position reassembly for sharded pipeline
//! stages ([PIPELINE-SHARD-PERSISTENT-POOL], [PIPELINE-DETERMINISM]).

use crate::fnv::sort_small_or_std;

/// Positioned chunk results paired with worker states before chunk sorting.
pub type Claimed<R, S> = (Vec<(usize, R)>, Vec<S>);

/// One worker's spawn slot paired with its claimed chunk results and state.
pub type WorkerOutcome<R, S> = (usize, Vec<(usize, R)>, S);

/// Restores worker spawn order across completed worker outcomes regardless
/// of the order in which workers finished ([PIPELINE-DETERMINISM]).
#[must_use]
pub fn order_worker_outcomes<R, S>(mut outcomes: Vec<WorkerOutcome<R, S>>) -> Claimed<R, S> {
    sort_small_or_std(&mut outcomes, |(left, _, _), (right, _, _)| left.cmp(right));
    let total_chunks: usize = outcomes.iter().map(|(_, done, _)| done.len()).sum();
    let mut claimed: Vec<(usize, R)> = Vec::with_capacity(total_chunks);
    let mut states: Vec<S> = Vec::with_capacity(outcomes.len());
    for (_, done, state) in outcomes {
        for item in done {
            claimed.push(item);
        }
        states.push(state);
    }
    (claimed, states)
}

/// Restores input chunk order across claimed chunk results regardless of
/// completion timing ([PIPELINE-DETERMINISM]).
#[must_use]
pub fn order_chunk_results<R>(mut claimed: Vec<(usize, R)>) -> Vec<R> {
    sort_small_or_std(&mut claimed, |(left, _), (right, _)| left.cmp(right));
    let mut ordered = Vec::with_capacity(claimed.len());
    for (_, result) in claimed {
        ordered.push(result);
    }
    ordered
}

#[cfg(test)]
mod tests {
    use super::{order_chunk_results, order_worker_outcomes};

    #[test]
    fn reassembly_restores_spawn_and_input_order() {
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
        assert_eq!(states, vec!["worker-0", "worker-1", "worker-2"]);
        assert_eq!(order_chunk_results(claimed), vec![0, 10, 20, 30]);
    }
}

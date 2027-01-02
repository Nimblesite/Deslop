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

#[cfg(kani)]
mod kani_proofs {
    use super::{order_chunk_results, order_worker_outcomes};

    /// [PIPELINE-SHARD-PERSISTENT-POOL] Any completion permutation of 3 workers
    /// claiming 0..=2 chunks each across 4 distinct positions reassembles into
    /// exact spawn order and exact input chunk order.
    #[kani::proof]
    #[kani::unwind(6)]
    fn map_chunks_preserves_order() {
        let s0: u8 = kani::any();
        let s1: u8 = kani::any();
        let s2: u8 = kani::any();
        kani::assume(s0 < 3 && s1 < 3 && s2 < 3);
        kani::assume(s0 != s1 && s0 != s2 && s1 != s2);

        let c0: u8 = kani::any();
        let c1: u8 = kani::any();
        let c2: u8 = kani::any();
        let c3: u8 = kani::any();
        kani::assume(c0 < 4 && c1 < 4 && c2 < 4 && c3 < 4);
        kani::assume(c0 != c1 && c0 != c2 && c0 != c3 && c1 != c2 && c1 != c3 && c2 != c3);

        // Partition the 4 chunks across the 3 workers with 0, 1, or 2 chunks per worker.
        let split_a: usize = kani::any();
        let split_b: usize = kani::any();
        kani::assume(split_a <= 2 && split_b <= 2 && split_a + split_b <= 4);
        let split_c = 4 - split_a - split_b;
        kani::assume(split_c <= 2);

        let all = [
            (usize::from(c0), c0.wrapping_add(10)),
            (usize::from(c1), c1.wrapping_add(10)),
            (usize::from(c2), c2.wrapping_add(10)),
            (usize::from(c3), c3.wrapping_add(10)),
        ];
        let mut w0 = Vec::with_capacity(2);
        let mut w1 = Vec::with_capacity(2);
        let mut w2 = Vec::with_capacity(2);
        for (idx, &entry) in all.iter().enumerate() {
            if idx < split_a {
                w0.push(entry);
            } else if idx < split_a + split_b {
                w1.push(entry);
            } else {
                w2.push(entry);
            }
        }

        let outcomes = vec![
            (usize::from(s0), w0, s0.wrapping_add(100)),
            (usize::from(s1), w1, s1.wrapping_add(100)),
            (usize::from(s2), w2, s2.wrapping_add(100)),
        ];
        let (claimed, states) = order_worker_outcomes(outcomes);
        let ordered = order_chunk_results(claimed);
        assert_eq!(states.len(), 3);
        assert_eq!(states.first(), Some(&100));
        assert_eq!(states.get(1), Some(&101));
        assert_eq!(states.get(2), Some(&102));
        assert_eq!(ordered.len(), 4);
        assert_eq!(ordered.first(), Some(&10));
        assert_eq!(ordered.get(1), Some(&11));
        assert_eq!(ordered.get(2), Some(&12));
        assert_eq!(ordered.get(3), Some(&13));
    }
}

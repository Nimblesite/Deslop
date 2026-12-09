//! Bounded per-endpoint and shared read-only overlap memos
//! ([FUSED-SHARED-SUBTREE-MEMO], [PERF-FLUTTER-TODO-MEMORY]).

use std::{collections::HashMap, sync::Arc};

use super::core::{compute_facts, EndpointFacts};
use crate::{
    content::{ENDPOINT_MEMO_MAX_NODES, SHARED_FOLD_MAX_NODES},
    fingerprint::Fingerprint,
    observe::bump,
    pair::{CandidatePair, SHARED_SUBTREE_MIN_OVERLAP},
    state::FileId,
};

/// Identity of one endpoint's resolved range, for the view memo.
pub(super) type EndpointKey = (FileId, usize, usize, [u8; 32], usize);

/// Memo key for a measured pair: the ordered Merkle hashes of the two
/// endpoints ([FUSED-SHARED-SUBTREE-MEMO]). Hash equality pins the
/// whole normalised structure — the premise the `1.0` short-circuit
/// already stands on — so every byte-offset copy of one structural
/// pair shares this key, and the measurement runs once per *structure*
/// rather than once per byte-range combination
/// (`a_fleet_of_identical_windows_costs_one_alignment`).
pub(super) type PairKey = ([u8; 32], [u8; 32]);

/// Bounded endpoint-memo storage keyed by [`EndpointKey`] and capped by total
/// retained [`Fingerprint::node_count`] mass ([PERF-FLUTTER-TODO-MEMORY]).
#[derive(Debug)]
pub(super) struct NodeBudgetMap<V> {
    /// Cached values for recently seen endpoints.
    entries: HashMap<EndpointKey, V>,
    /// Sum of `key.4.max(1)` (`Fingerprint::node_count`) across `entries`.
    retained_nodes: usize,
}

impl<V> Default for NodeBudgetMap<V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            retained_nodes: 0,
        }
    }
}

impl<V> NodeBudgetMap<V> {
    /// Looks up one cached endpoint without mutating retention accounting.
    pub(super) fn get(&self, key: &EndpointKey) -> Option<&V> {
        self.entries.get(key)
    }

    /// Retains `value` under [`ENDPOINT_MEMO_MAX_NODES`], rotating the map
    /// before exceeding the node budget and skipping oversized single entries.
    pub(super) fn insert(&mut self, key: EndpointKey, value: V) {
        let weight = key.4.max(1);
        if weight > ENDPOINT_MEMO_MAX_NODES {
            return;
        }
        if self.retained_nodes.saturating_add(weight) > ENDPOINT_MEMO_MAX_NODES {
            self.entries.clear();
            self.retained_nodes = 0;
        }
        if self.entries.insert(key, value).is_none() {
            self.retained_nodes = self.retained_nodes.saturating_add(weight);
        }
    }

    /// Total retained node mass across all entries (for bounded-memory tests).
    #[cfg(test)]
    pub(super) const fn retained_nodes(&self) -> usize {
        self.retained_nodes
    }

    /// Whether no entries are currently retained (for bounded-memory tests).
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Shared read-only per-endpoint facts built once per parallel fold and read
/// by every worker without duplicating `HashMap` storage.
#[derive(Debug, Clone)]
pub(crate) struct SharedFactsMemo(pub(super) Arc<HashMap<EndpointKey, EndpointFacts>>);

impl SharedFactsMemo {
    /// Pre-computes per-endpoint facts (`resolvable`, `single_emitted`,
    /// `heaviest_literal`) into one read-only map bounded by
    /// [`SHARED_FOLD_MAX_NODES`].
    pub(super) fn prewarm(trees: &dyn crate::ast::TreeSource, endpoints: &[&Fingerprint]) -> Self {
        let mut map = HashMap::new();
        let mut retained = 0_usize;
        for &endpoint in endpoints {
            let key = endpoint_key(endpoint);
            if map.contains_key(&key) {
                continue;
            }
            let weight = key.4.max(1);
            if retained.saturating_add(weight) > SHARED_FOLD_MAX_NODES {
                break;
            }
            let _prev = map.insert(key, compute_facts(trees, endpoint));
            retained = retained.saturating_add(weight);
        }
        Self(Arc::new(map))
    }
}

/// Shared read-only exact alignments rescued during the rescue pass, built once
/// per render and read by every worker without per-worker copying or eviction
/// ([FUSED-SHARED-SUBTREE-MEMO], #700).
#[derive(Debug, Clone, Default)]
pub(crate) struct SharedExactMemo(pub(super) Arc<HashMap<PairKey, f64>>);

impl SharedExactMemo {
    /// Builds one read-only map of rescued exact alignments (`score >= floor`,
    /// distinct Merkle hashes) shared by every worker of the render (#700).
    pub(super) fn build(pairs: &[CandidatePair], fingerprints: &[Fingerprint]) -> Self {
        let mut map = HashMap::new();
        for pair in pairs {
            let score = pair.shared_subtree_overlap;
            if !(SHARED_SUBTREE_MIN_OVERLAP..=1.0).contains(&score) {
                continue;
            }
            if let Some((left, right)) = fingerprints
                .get(pair.left)
                .zip(fingerprints.get(pair.right))
            {
                if left.hash != right.hash {
                    let _prev = map.insert(pair_key(left, right), score);
                }
            }
        }
        Self(Arc::new(map))
    }
}

/// The endpoint's full identity. A wrapper and its child can have the same
/// file and byte range but different structures and node counts.
pub(super) fn endpoint_key(endpoint: &Fingerprint) -> EndpointKey {
    (
        endpoint.file_id,
        endpoint.byte_range.start,
        endpoint.byte_range.end,
        endpoint.hash,
        endpoint.node_count,
    )
}

/// Order-insensitive memo key for a measured pair
/// ([FUSED-SHARED-SUBTREE-MEMO]).
pub(super) fn pair_key(left: &Fingerprint, right: &Fingerprint) -> PairKey {
    if left.hash <= right.hash {
        (left.hash, right.hash)
    } else {
        (right.hash, left.hash)
    }
}

/// The value `memo` holds for `key`, counting the read in `hits`.
pub(super) fn memo_hit(memo: &HashMap<PairKey, f64>, key: &PairKey, hits: &mut u64) -> Option<f64> {
    let cached = *memo.get(key)?;
    bump(hits);
    Some(cached)
}

//! Exact-fingerprint frontier reuse ([FUSED-CONTENT-GATE-MEMO]).

use std::{
    collections::{HashMap, HashSet},
    hash::BuildHasher,
    sync::Arc,
};

use super::{
    frontier::{member_content, Population},
    has_hard_contradiction, measure_core_contents, pair_contradiction, pair_evidence,
    pair_gate_evidence, pair_kind_evidence, ContentEvidence, MemberContent, PairScope,
};
use crate::{fingerprint::Fingerprint, state::FileId};

/// Shared read-only frontier map built once per parallel fold and read by
/// every worker without duplicating `HashMap` storage.
#[derive(Clone)]
pub(crate) struct SharedContentMemo(Arc<HashMap<Fingerprint, Option<Arc<MemberContent>>>>);

/// Reuses the parsed content frontier of one fingerprint during a render,
/// bounded by total retained [`Fingerprint::node_count`] mass
/// ([PERF-FLUTTER-TODO-MEMORY]).
#[derive(Default)]
pub(crate) struct ContentMeasurer {
    /// Read-only pre-warmed frontiers shared across parallel fold workers.
    shared: Option<SharedContentMemo>,
    /// Exact endpoint identity includes file, range, shape and node mass.
    endpoints: HashMap<Fingerprint, Option<Arc<MemberContent>>>,
    /// Sum of retained `node_weight(fingerprint.node_count)` in `endpoints`.
    retained_nodes: usize,
    /// Recently reused endpoints retained across bounded cache rotations.
    reused: HashSet<Fingerprint>,
    /// Sum of retained `node_weight(fingerprint.node_count)` in `reused`.
    reused_nodes: usize,
    /// Cache reads observed by deterministic work-count tests.
    #[cfg(test)]
    hits: usize,
}

/// Retained node-mass budget per endpoint memo ([PERF-FLUTTER-TODO-MEMORY]).
/// Caps total `Fingerprint::node_count` rather than entry count so giant
/// table windows cannot multiply memory across parallel workers while small
/// endpoints still fit thousands of entries.
pub(crate) const ENDPOINT_MEMO_MAX_NODES: usize = 32_768;
/// One shared read-only fold overlay replaces per-worker copies across the
/// worker pool and is dropped immediately after the single large fold finishes.
/// Two million nodes (~30 MiB once in `Arc`) covers 20k+ small-member table
/// folds without thrashing while still capping giant-window folds.
pub(crate) const SHARED_FOLD_MAX_NODES: usize = 2_097_152;
/// Retained hot node mass leaves room for newly encountered frontiers.
const CONTENT_FRONTIER_HOT_MAX_NODES: usize = ENDPOINT_MEMO_MAX_NODES / 4;

/// Minimum non-zero node weight charged to an endpoint memo entry.
const fn node_weight(node_count: usize) -> usize {
    if node_count == 0 {
        1
    } else {
        node_count
    }
}

/// Result of looking up an endpoint in the content frontier memo.
enum CachedFrontier {
    /// Endpoint was found (resolved or known unresolvable).
    Hit(Option<Arc<MemberContent>>),
    /// Endpoint has not been cached yet.
    Miss,
}

impl ContentMeasurer {
    /// Builds one read-only frontier map over `endpoints` bounded by
    /// [`ENDPOINT_MEMO_MAX_NODES`], shared across parallel fold workers without
    /// cloning map storage.
    pub(crate) fn prewarm_shared<S: BuildHasher, L: BuildHasher>(
        endpoints: &[&Fingerprint],
        trees: &dyn crate::ast::TreeSource,
        sources: &HashMap<FileId, Vec<u8>, S>,
        languages: &HashMap<FileId, &'static str, L>,
    ) -> SharedContentMemo {
        let mut map = HashMap::new();
        let mut retained = 0_usize;
        for &fingerprint in endpoints {
            if map.contains_key(fingerprint) {
                continue;
            }
            let weight = node_weight(fingerprint.node_count);
            if retained.saturating_add(weight) > SHARED_FOLD_MAX_NODES {
                break;
            }
            let measured = member_content(fingerprint, trees, sources, languages).map(Arc::new);
            drop(map.insert(fingerprint.clone(), measured));
            retained = retained.saturating_add(weight);
        }
        SharedContentMemo(Arc::new(map))
    }

    /// Creates a worker measurer that reads `shared` before touching its local
    /// node-mass-bounded memo.
    pub(crate) fn with_shared(shared: SharedContentMemo) -> Self {
        Self {
            shared: Some(shared),
            ..Self::default()
        }
    }

    /// Returns the endpoint's content frontier when its tree and bytes resolve.
    pub(super) fn member<S: BuildHasher, L: BuildHasher>(
        &mut self,
        fingerprint: &Fingerprint,
        trees: &dyn crate::ast::TreeSource,
        sources: &HashMap<FileId, Vec<u8>, S>,
        languages: &HashMap<FileId, &'static str, L>,
    ) -> Option<Arc<MemberContent>> {
        if let CachedFrontier::Hit(cached) = self.lookup_cached(fingerprint) {
            return cached;
        }
        let measured = member_content(fingerprint, trees, sources, languages).map(Arc::new);
        self.remember(fingerprint, measured.clone());
        measured
    }

    /// Checks the shared fold overlay, then the local node-mass-bounded memo.
    fn lookup_cached(&mut self, fingerprint: &Fingerprint) -> CachedFrontier {
        if let Some(cached) = self.shared.as_ref().and_then(|map| map.0.get(fingerprint)) {
            return CachedFrontier::Hit(cached.clone());
        }
        let Some(cached) = self.endpoints.get(fingerprint).cloned() else {
            return CachedFrontier::Miss;
        };
        self.mark_reused(fingerprint);
        #[cfg(test)]
        {
            self.hits = self.hits.saturating_add(1);
        }
        CachedFrontier::Hit(cached)
    }

    /// Records `fingerprint` as hot within [`CONTENT_FRONTIER_HOT_MAX_NODES`].
    fn mark_reused(&mut self, fingerprint: &Fingerprint) {
        let weight = node_weight(fingerprint.node_count);
        if self.reused_nodes.saturating_add(weight) <= CONTENT_FRONTIER_HOT_MAX_NODES
            && self.reused.insert(fingerprint.clone())
        {
            self.reused_nodes = self.reused_nodes.saturating_add(weight);
        }
    }

    /// Retains `measured` under [`ENDPOINT_MEMO_MAX_NODES`], rotating cold
    /// entries first and dropping entries that alone exceed the budget.
    fn remember(&mut self, fingerprint: &Fingerprint, measured: Option<Arc<MemberContent>>) {
        let weight = node_weight(fingerprint.node_count);
        if weight > ENDPOINT_MEMO_MAX_NODES {
            return;
        }
        if self.retained_nodes.saturating_add(weight) > ENDPOINT_MEMO_MAX_NODES {
            self.rotate_for(weight);
        }
        if self
            .endpoints
            .insert(fingerprint.clone(), measured)
            .is_none()
        {
            self.retained_nodes = self.retained_nodes.saturating_add(weight);
        }
    }

    /// Evicts cold entries, or clears completely if hot entries leave no room
    /// for `incoming_weight`.
    fn rotate_for(&mut self, incoming_weight: usize) {
        self.endpoints.retain(|key, _| self.reused.contains(key));
        self.reused.clear();
        self.reused_nodes = 0;
        self.retained_nodes = self
            .endpoints
            .keys()
            .map(|key| node_weight(key.node_count))
            .sum();
        if self.retained_nodes.saturating_add(incoming_weight) > ENDPOINT_MEMO_MAX_NODES {
            self.endpoints.clear();
            self.retained_nodes = 0;
        }
    }

    /// Cache reads completed without rebuilding a frontier.
    #[cfg(test)]
    pub(crate) const fn hits(&self) -> usize {
        self.hits
    }

    /// Resolves two endpoint frontiers once for their whole and core evidence.
    pub(crate) fn pair<S: BuildHasher, L: BuildHasher>(
        &mut self,
        endpoints: (&Fingerprint, &Fingerprint),
        trees: &dyn crate::ast::TreeSource,
        sources: &HashMap<FileId, Vec<u8>, S>,
        languages: &HashMap<FileId, &'static str, L>,
    ) -> ContentPair {
        ContentPair {
            left: self.member(endpoints.0, trees, sources, languages),
            right: self.member(endpoints.1, trees, sources, languages),
        }
    }
}

/// Cached whole frontiers of one pair, reused by the aligned-core gate.
pub(crate) struct ContentPair {
    /// First whole-endpoint frontier, when resolvable.
    left: Option<Arc<MemberContent>>,
    /// Second whole-endpoint frontier, when resolvable.
    right: Option<Arc<MemberContent>>,
}

impl ContentPair {
    /// [FUSED-CONTENT-GATE-EXACT-FRONTIER] Both resolved endpoints carry
    /// identical ordered authored keys. Raw byte or Merkle equality alone
    /// cannot establish this when collapsed leaves partition differently.
    pub(crate) fn same_frontier_keys(&self) -> bool {
        self.resolved()
            && self
                .whole_refs()
                .is_some_and(|(left, right)| left.keys == right.keys)
    }

    /// Identical authored keys and no canonical semantic contradiction
    /// prove whole agreement without rename or literal measurement.
    pub(crate) fn exact_frontier_match<S: BuildHasher>(
        &self,
        sources: &HashMap<FileId, Vec<u8>, S>,
    ) -> bool {
        self.same_frontier_keys()
            && self
                .whole_refs()
                .is_some_and(|(left, right)| pair_contradiction(left, right, sources).is_none())
    }

    /// Whether both endpoint frontiers resolved. This is the same
    /// measured bit whole-pair evidence would report, without running
    /// agreement, rename, or contradiction calculations
    /// ([FUSED-CONTENT-GATE-MEMO]).
    pub(crate) fn resolved(&self) -> bool {
        self.left.is_some() && self.right.is_some()
    }

    /// [FUSED-SHARED-SUBTREE-HARD-CONTENT] Whether every aligned core
    /// must fail: an unresolved endpoint cannot yield measured core
    /// evidence, and a hard whole-endpoint contradiction is carried
    /// unchanged into every core verdict.
    pub(crate) fn rejects_every_core<S: BuildHasher>(
        &self,
        sources: &HashMap<FileId, Vec<u8>, S>,
    ) -> bool {
        match self.whole_refs() {
            Some(whole) => has_hard_contradiction(whole, sources),
            None => true,
        }
    }

    /// Measures the whole pair with the canonical content evidence algebra.
    pub(crate) fn whole<S: BuildHasher>(
        &self,
        sources: &HashMap<FileId, Vec<u8>, S>,
        scope: PairScope,
    ) -> ContentEvidence {
        pair_evidence(self.whole_refs(), sources, scope)
    }

    /// Measures the whole pair for [`crate::buckets::ClusterKind`]
    /// classification without running rename axes when agreement and
    /// contradiction already fix the exact classification.
    pub(crate) fn whole_for_kind<S: BuildHasher>(
        &self,
        sources: &HashMap<FileId, Vec<u8>, S>,
        scope: PairScope,
        decisive_agreement_floor: Option<f64>,
        shape_only_max_content: f64,
        embedding_supports: bool,
    ) -> ContentEvidence {
        pair_kind_evidence(
            self.whole_refs(),
            sources,
            scope,
            decisive_agreement_floor,
            shape_only_max_content,
            embedding_supports,
        )
    }

    /// Whether either resolved frontier holds an external method call target.
    pub(crate) fn has_external_calls(&self) -> bool {
        self.whole_refs().is_some_and(|(left, right)| {
            left.external_calls.iter().any(Option::is_some)
                || right.external_calls.iter().any(Option::is_some)
        })
    }

    /// Whether either resolved frontier holds a composite literal group.
    pub(crate) fn has_literal_groups(&self) -> bool {
        self.whole_refs().is_some_and(|(left, right)| {
            left.keys.iter().any(|key| key.literal_group.is_some())
                || right.keys.iter().any(|key| key.literal_group.is_some())
        })
    }

    /// Whether aligned identifier positions contain at least one substitution.
    pub(crate) fn has_substituted_identifiers(&self) -> bool {
        self.whole_refs().is_some_and(|(left, right)| {
            left.keys.len() == right.keys.len()
                && left.keys.iter().zip(right.keys.iter()).any(|(l, r)| {
                    l.population == Population::Identifier
                        && r.population == Population::Identifier
                        && l.key != r.key
                })
        })
    }

    /// Measures whole frontiers directly as an aligned core when the entire
    /// pair is already the aligned core (skipping slice/concatenation).
    pub(crate) fn whole_as_core<S: BuildHasher>(
        &self,
        sources: &HashMap<FileId, Vec<u8>, S>,
        scope: PairScope,
    ) -> ContentEvidence {
        pair_evidence(self.whole_refs(), sources, scope)
    }

    /// Measures the whole pair for the gate's verdict at `floor`, stopping
    /// at the first decisive axis ([FUSED-CONTENT-GATE-ORDER]).
    pub(crate) fn gate<S: BuildHasher>(
        &self,
        sources: &HashMap<FileId, Vec<u8>, S>,
        scope: PairScope,
        floor: f64,
    ) -> ContentEvidence {
        pair_gate_evidence(self.whole_refs(), sources, scope, floor)
    }

    /// Measures shared aligned code with the same resolved whole frontiers.
    pub(crate) fn core<S: BuildHasher>(
        &self,
        core: &[(Fingerprint, Fingerprint)],
        sources: &HashMap<FileId, Vec<u8>, S>,
        scope: PairScope,
    ) -> ContentEvidence {
        self.whole_refs()
            .map_or_else(ContentEvidence::unmeasured, |whole| {
                measure_core_contents(core, whole, sources, scope)
            })
    }

    /// Both frontiers, or no measured pair if either endpoint is unresolved.
    fn whole_refs(&self) -> Option<(&MemberContent, &MemberContent)> {
        self.left.as_deref().zip(self.right.as_deref())
    }
}
#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Arc};

    use super::{
        node_weight, ContentMeasurer, ContentPair, CONTENT_FRONTIER_HOT_MAX_NODES,
        ENDPOINT_MEMO_MAX_NODES,
    };
    use crate::{
        ast::{ByteRange, NormalizedNode},
        content::{
            measure_aligned_core, measure_pair_content_indexed, ContentEvidence, MemberContent,
            PairScope,
        },
        fingerprint::{collect_fingerprints, Fingerprint},
        lang::LanguageParser,
        registry_fixtures::rust_pair_ids,
        state::FileId,
    };

    const SOURCE: &str = "fn accumulate(bound: u32) -> u32 { if bound == 0 { return 0; } let mut running = 0; for step in 0..bound { running = running + step; } running } fn aggregate(limit: u32) -> u32 { if limit == 0 { return 0; } let mut total = 0; for cursor in 0..limit { total = total + cursor; total = total + 2; } total }";
    const EVERY_SUBTREE: usize = 1;
    const LANGUAGE: &str = "rust";
    const UNRESOLVABLE_OFFSET: usize = usize::MAX;
    /// Leading hash bytes a cold endpoint's ordinal overwrites.
    const ORDINAL_HASH_BYTES: usize = size_of::<usize>();
    /// Cold rounds per rotation the hot-anchor test runs.
    const ROTATION_ROUNDS: usize = 2;
    const FIRST_ENDPOINT: usize = 0;
    /// Distance of the last element from the end of a slice.
    const LAST_FROM_END: usize = 1;
    const WHOLE_SCOPE: PairScope = PairScope {
        same_file: true,
        interior: false,
        core: false,
    };

    /// One parsed [`SOURCE`] tree with its inputs and a fresh measurer.
    struct Harness {
        tree: NormalizedNode,
        fingerprints: Vec<Fingerprint>,
        sources: HashMap<FileId, Vec<u8>>,
        languages: HashMap<FileId, &'static str>,
        measurer: ContentMeasurer,
    }

    impl Harness {
        fn new() -> Result<Self, String> {
            let (tree, fingerprints) = fixture()?;
            let (sources, languages) = inputs(tree.file_id);
            Ok(Self {
                tree,
                fingerprints,
                sources,
                languages,
                measurer: ContentMeasurer::default(),
            })
        }

        /// The first collected fingerprint.
        fn first(&self) -> Result<Fingerprint, String> {
            self.endpoint(FIRST_ENDPOINT, "first endpoint exists")
        }

        /// The last collected fingerprint.
        fn last(&self) -> Result<Fingerprint, String> {
            let index = self.fingerprints.len().saturating_sub(LAST_FROM_END);
            self.endpoint(index, "last endpoint exists")
        }

        /// The collected fingerprint at `index`, or `missing` when there is none.
        fn endpoint(&self, index: usize, missing: &str) -> Result<Fingerprint, String> {
            self.fingerprints
                .get(index)
                .cloned()
                .ok_or_else(|| missing.to_string())
        }

        fn member(&mut self, fingerprint: &Fingerprint) -> Option<Arc<MemberContent>> {
            let trees = trees(&self.tree);
            self.measurer
                .member(fingerprint, &trees, &self.sources, &self.languages)
        }

        fn pair(&mut self, endpoints: (&Fingerprint, &Fingerprint)) -> ContentPair {
            let trees = trees(&self.tree);
            self.measurer
                .pair(endpoints, &trees, &self.sources, &self.languages)
        }
    }

    /// The harness tree, keyed for the memo lookups.
    fn trees(tree: &NormalizedNode) -> HashMap<FileId, &NormalizedNode> {
        HashMap::from([(tree.file_id, tree)])
    }

    // [FUSED-CONTENT-GATE-MEMO] A cheap resolution bit must mean exactly
    // what the full content algebra's `measured` bit means.
    #[test]
    fn resolved_matches_whole_evidence_for_present_and_missing_endpoints() -> Result<(), String> {
        let mut harness = Harness::new()?;
        let endpoint = harness.first()?;
        let resolved = harness.pair((&endpoint, &endpoint));
        assert!(resolved.resolved(), "a present endpoint resolves");
        assert!(
            resolved.same_frontier_keys(),
            "the same authored frontier matches itself"
        );
        assert!(resolved.exact_frontier_match(&harness.sources));
        assert_eq!(
            resolved.resolved(),
            resolved.whole(&harness.sources, WHOLE_SCOPE).measured
        );
        let missing = unresolvable(&endpoint);
        let unresolved = harness.pair((&endpoint, &missing));
        assert!(
            !unresolved.resolved(),
            "an invalid byte range cannot resolve"
        );
        assert!(!unresolved.same_frontier_keys());
        assert!(!unresolved.exact_frontier_match(&harness.sources));
        assert_eq!(
            unresolved.resolved(),
            unresolved.whole(&harness.sources, WHOLE_SCOPE).measured
        );
        Ok(())
    }

    fn fixture() -> Result<(NormalizedNode, Vec<Fingerprint>), String> {
        let file_id = rust_pair_ids().0;
        let tree = crate::lang::rust_lang::PARSER
            .parse_and_normalize(SOURCE.as_bytes(), file_id)
            .map_err(|error| error.to_string())?;
        let fingerprints = collect_fingerprints(&tree, EVERY_SUBTREE);
        Ok((tree, fingerprints))
    }

    fn inputs(file_id: FileId) -> (HashMap<FileId, Vec<u8>>, HashMap<FileId, &'static str>) {
        (
            HashMap::from([(file_id, SOURCE.as_bytes().to_vec())]),
            HashMap::from([(file_id, LANGUAGE)]),
        )
    }

    /// `anchor` with its leading hash bytes replaced by `ordinal`: an
    /// endpoint of the same shape the memo has never measured.
    fn cold(anchor: &Fingerprint, ordinal: usize) -> Fingerprint {
        let mut cold = anchor.clone();
        cold.hash[..ORDINAL_HASH_BYTES].copy_from_slice(&ordinal.to_le_bytes());
        cold
    }

    /// `endpoint` moved to a byte range no tree can resolve.
    fn unresolvable(endpoint: &Fingerprint) -> Fingerprint {
        let mut missing = endpoint.clone();
        missing.byte_range = ByteRange {
            start: UNRESOLVABLE_OFFSET,
            end: UNRESOLVABLE_OFFSET,
        };
        missing
    }

    /// Two fingerprints of one byte span whose normalised shapes differ.
    fn same_range_pair(fingerprints: &[Fingerprint]) -> Option<(Fingerprint, Fingerprint)> {
        fingerprints.iter().find_map(|first| {
            fingerprints
                .iter()
                .find(|second| first.byte_range == second.byte_range && first.hash != second.hash)
                .map(|second| (first.clone(), second.clone()))
        })
    }

    // [FUSED-CONTENT-GATE-MEMO] One byte span can name two normalised
    // structures. Both need their own reusable frontier.
    #[test]
    fn same_range_fingerprints_keep_distinct_cached_frontiers() -> Result<(), String> {
        let mut harness = Harness::new()?;
        let (wrapper, child) =
            same_range_pair(&harness.fingerprints).ok_or("same-range pair exists")?;
        let first = harness.member(&wrapper).ok_or("wrapper resolves")?;
        let second = harness.member(&child).ok_or("child resolves")?;
        let repeated = harness.member(&wrapper).ok_or("wrapper reuses")?;
        assert_eq!(first.shape, wrapper.hash);
        assert_eq!(second.shape, child.hash);
        assert!(
            !Arc::ptr_eq(&first, &second),
            "different fingerprints need distinct frontiers"
        );
        assert!(
            Arc::ptr_eq(&first, &repeated),
            "repeat endpoint should reuse its frontier"
        );
        Ok(())
    }

    // [FUSED-CONTENT-GATE-MEMO] A full cache must still accept later
    // endpoints rather than permanently recomputing the long tail.
    #[test]
    fn later_frontiers_are_reused_after_cache_rotation() -> Result<(), String> {
        let mut harness = Harness::new()?;
        let anchor = harness.first()?;
        let fill_count = ENDPOINT_MEMO_MAX_NODES / node_weight(anchor.node_count) + 1;
        for ordinal in 0..fill_count {
            drop(harness.member(&cold(&anchor, ordinal)));
        }
        let first = harness.member(&anchor).ok_or("first resolves")?;
        let second = harness.member(&anchor).ok_or("repeat resolves")?;
        assert!(
            Arc::ptr_eq(&first, &second),
            "later endpoint must be cached"
        );
        Ok(())
    }

    // [FUSED-CONTENT-GATE-MEMO] A repeated anchor survives cold endpoints, and
    // retained node mass stays within the budget even for oversized windows.
    #[test]
    fn hot_frontier_survives_cache_rotation() -> Result<(), String> {
        let mut harness = Harness::new()?;
        let anchor = harness.first()?;
        let original = harness.member(&anchor).ok_or("anchor resolves")?;
        let fill_count = ENDPOINT_MEMO_MAX_NODES / node_weight(anchor.node_count) + 1;
        let rounds = fill_count.saturating_mul(ROTATION_ROUNDS);
        for ordinal in 0..rounds {
            drop(harness.member(&cold(&anchor, ordinal)));
            assert!(harness.measurer.retained_nodes <= ENDPOINT_MEMO_MAX_NODES);
            assert!(harness.measurer.reused_nodes <= CONTENT_FRONTIER_HOT_MAX_NODES);
            let reused = harness.member(&anchor).ok_or("anchor still resolves")?;
            assert!(
                Arc::ptr_eq(&original, &reused),
                "hot anchor was rebuilt at {ordinal}"
            );
        }
        let mut oversized = cold(&anchor, rounds);
        oversized.node_count = ENDPOINT_MEMO_MAX_NODES.saturating_add(1);
        drop(harness.member(&oversized));
        assert!(harness.measurer.retained_nodes <= ENDPOINT_MEMO_MAX_NODES);
        assert!(
            !harness.measurer.endpoints.contains_key(&oversized),
            "oversized endpoint must not blow past the node budget"
        );
        Ok(())
    }

    // [FUSED-CONTENT-GATE-MEMO] Caching changes neither the whole-content
    // evidence nor the aligned-core verdict for the same exact endpoint.
    #[test]
    fn cached_pair_matches_uncached_whole_and_core_evidence() -> Result<(), String> {
        let mut harness = Harness::new()?;
        let endpoint = harness.first()?;
        let pair = harness.pair((&endpoint, &endpoint));
        let core_scope = PairScope {
            core: true,
            ..WHOLE_SCOPE
        };
        let core = [(endpoint.clone(), endpoint.clone())];
        let trees = trees(&harness.tree);
        let uncached_whole = measure_pair_content_indexed(
            &endpoint,
            &endpoint,
            &trees,
            &harness.sources,
            &harness.languages,
            false,
        );
        let uncached_core = measure_aligned_core(
            (&endpoint, &endpoint),
            &core,
            &trees,
            &harness.sources,
            &harness.languages,
            core_scope,
        );
        assert_evidence_eq(pair.whole(&harness.sources, WHOLE_SCOPE), uncached_whole);
        assert_evidence_eq(
            pair.core(&core, &harness.sources, core_scope),
            uncached_core,
        );
        Ok(())
    }

    // [FUSED-CONTENT-GATE-ORDER] The gate's ordered measurement reaches
    // the full measurement's verdict at every floor, for a pair agreement
    // alone decides and for one only the rename axes can decide.
    #[test]
    fn gate_measurement_matches_whole_verdict_at_every_floor() -> Result<(), String> {
        const FLOORS: [f64; 5] = [0.0, 0.5, 0.7, 0.85, 1.0];
        let mut harness = Harness::new()?;
        let first = harness.first()?;
        let last = harness.last()?;
        for (left, right) in [(&first, &first), (&first, &last), (&last, &first)] {
            let pair = harness.pair((left, right));
            let whole = pair.whole(&harness.sources, WHOLE_SCOPE);
            for floor in FLOORS {
                let gate = pair.gate(&harness.sources, WHOLE_SCOPE, floor);
                assert_eq!(gate.clears(floor), whole.clears(floor), "floor {floor}");
                assert_eq!(gate.measured, whole.measured);
                assert_eq!(gate.contradiction, whole.contradiction);
                assert_eq!(gate.agreement.to_bits(), whole.agreement.to_bits());
                if !whole.clears(floor) {
                    assert_eq!(gate.consistent_rename, whole.consistent_rename);
                    assert_eq!(
                        gate.rename_consistency.to_bits(),
                        whole.rename_consistency.to_bits()
                    );
                }
            }
        }
        Ok(())
    }

    fn assert_evidence_eq(actual: ContentEvidence, expected: ContentEvidence) {
        assert_eq!(actual.agreement.to_bits(), expected.agreement.to_bits());
        assert_eq!(
            actual.rename_consistency.to_bits(),
            expected.rename_consistency.to_bits()
        );
        assert_eq!(
            actual.literal_fraction.to_bits(),
            expected.literal_fraction.to_bits()
        );
        assert_eq!(actual.consistent_rename, expected.consistent_rename);
        assert_eq!(actual.measured, expected.measured);
        assert_eq!(actual.contradiction, expected.contradiction);
    }
}

//! Pair-content admission guard before transitive closure ([FUSED-CONTENT-GATE]).

use std::{collections::HashMap, hash::BuildHasher, num::NonZeroUsize};

use super::{
    token_carried, CandidatePair, ExactClones, EMBEDDING_SUPPORT_FLOOR, FUSED_THRESHOLD,
    LSH_ONLY_MIN_JACCARD, SHARED_SUBTREE_MIN_NODE_COUNT, SHARED_SUBTREE_MIN_OVERLAP,
};
use crate::{
    ast::NormalizedNode,
    buckets::{CONTENT_PROMOTE_FLOOR, CONTENT_SUPPORT_FLOOR},
    cluster::scope::DeclarationScopes,
    cluster_filters::{is_embedding_role_mismatch, ParseCache},
    content::{ContentEvidence, ContentMeasurer, PairScope},
    fingerprint::{endpoint_pair, Fingerprint},
    state::FileId,
};

mod authored_scope;
mod literal_bound;
mod verdict;
use authored_scope::AuthoredScopeMemo;
use literal_bound::LiteralBoundMemo;
use verdict::GateVerdict;

/// Fewest candidate edges per worker worth sharding the gate for
/// ([`crate::shard::worker_count`]); every verdict is independent, so
/// the kept edges are the same in the same order on any worker count
/// ([PIPELINE-DETERMINISM]).
const GATE_SHARD_MIN_PAIRS: NonZeroUsize = match NonZeroUsize::new(8_192) {
    Some(floor) => floor,
    None => NonZeroUsize::MIN,
};
/// Candidate edges per claimed chunk.
const GATE_CHUNK_PAIRS: usize = 4_096;
/// Structural overlap at which normalised shape saturates the content guard.
const SHAPE_IDENTICAL_FLOOR: f64 = 0.99;
/// Token overlap at which `MinHash` is echoing saturated normalised shape.
const SATURATING_TOKEN_FLOOR: f64 = 0.95;
/// Exact authored-content agreement for identical resolved frontiers.
const EXACT_CONTENT_AGREEMENT: f64 = 1.0;
/// The content guard applies at shape saturation ([FUSED-CONTENT-GATE]
/// step 3), so the gate floor stays at `SHAPE_IDENTICAL_FLOOR`.
///
/// Removes candidate edges that fail an applicable pair-content guard.
///
/// This runs after rescue measurement, so `shared_subtree_overlap` is the
/// measured `S` for rescue-eligible non-Merkle pairs, and before closure, so
/// a rejected relation can never weld two component members together.
/// Verdicts are dealt to workers in chunks and reassembled in input order.
/// A pair `carried` answers keeps that verdict unmeasured
/// ([PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS]).
pub(crate) fn apply_pair_content_gate<L>(
    pairs: &mut Vec<CandidatePair>,
    fingerprints: &[Fingerprint],
    trees: &[NormalizedNode],
    sources: &HashMap<FileId, Vec<u8>>,
    languages: &HashMap<FileId, &'static str, L>,
    cache: &ParseCache,
    carried: &(dyn Fn(&CandidatePair) -> Option<bool> + Sync),
) where
    L: BuildHasher + Sync,
{
    let shared = GateShared::new(pairs, fingerprints, trees, sources, languages, cache);
    let workers = crate::shard::worker_count(pairs.len(), GATE_SHARD_MIN_PAIRS);
    let (kept, _gates) = crate::shard::map_chunks(
        pairs.chunks(GATE_CHUNK_PAIRS),
        workers,
        || PairGate::new(&shared),
        |gate, chunk: &[CandidatePair]| {
            chunk
                .iter()
                .filter(|pair| carried(pair).unwrap_or_else(|| gate.admits(pair, fingerprints)))
                .copied()
                .collect::<Vec<CandidatePair>>()
        },
    );
    *pairs = kept.into_iter().flatten().collect();
}

#[cfg(test)]
#[path = "content_gate/memo_tests.rs"]
mod memo_tests;

/// Pass-wide inputs every gate verdict reads, built once per candidate
/// corpus and shared by every [`PairGate`] over it — the admission pass
/// and the copy-recovery walk ([FUSED-CANDIDATE-BUCKET-RECOVERY]) alike.
pub(crate) struct GateShared<'a, L: BuildHasher> {
    /// Every member's normalised tree by file.
    tree_index: HashMap<FileId, &'a NormalizedNode>,
    /// The exact whole-function clones a token-only pair may not merely
    /// wrap ([FUSED-SHARED-SUBTREE-ECHO]).
    anchors: ExactClones,
    /// Authored declarations per file, for the interior-window rule
    /// ([FUSED-CONTENT-GATE-INTERIOR]).
    scopes: DeclarationScopes<'a, L>,
    /// Raw source per file.
    sources: &'a HashMap<FileId, Vec<u8>>,
    /// Language per file.
    languages: &'a HashMap<FileId, &'static str, L>,
    /// Parse cache for the role guard.
    cache: &'a ParseCache,
}

impl<'a, L: BuildHasher> GateShared<'a, L> {
    /// Indexes the corpus once; `pairs` are the candidates whose exact
    /// whole-function clones anchor the echo rule.
    pub(crate) fn new(
        pairs: &[CandidatePair],
        fingerprints: &[Fingerprint],
        trees: &'a [NormalizedNode],
        sources: &'a HashMap<FileId, Vec<u8>>,
        languages: &'a HashMap<FileId, &'static str, L>,
        cache: &'a ParseCache,
    ) -> Self {
        let scopes = DeclarationScopes::new(trees, languages);
        let anchors = ExactClones::whole_functions_across_files(pairs, fingerprints, &scopes);
        Self {
            tree_index: crate::content::tree_index_of(trees),
            anchors,
            scopes,
            sources,
            languages,
            cache,
        }
    }
}

/// One sequence of gate verdicts over a shared corpus: the memos the
/// verdicts fill belong to this gate alone, so one gate per worker reads
/// the same inputs without sharing mutable state.
pub(crate) struct PairGate<'a, L: BuildHasher> {
    /// The corpus every verdict reads.
    shared: &'a GateShared<'a, L>,
    /// Cached authored-declaration roles for the one-vs-many guard.
    authored_scope: AuthoredScopeMemo,
    /// Cached heaviest literals ([FUSED-CONTENT-GATE-LITERAL-BOUND]).
    literal_bound: LiteralBoundMemo,
    /// Exact-fingerprint frontier reuse across this gate's verdicts.
    content: ContentMeasurer,
}

impl<'a, L: BuildHasher> PairGate<'a, L> {
    /// A gate with empty memos; they grow with the endpoints it judges
    /// ([FUSED-CONTENT-GATE-MEMO-SPARSE]).
    pub(crate) fn new(shared: &'a GateShared<'a, L>) -> Self {
        Self {
            shared,
            authored_scope: AuthoredScopeMemo::default(),
            literal_bound: LiteralBoundMemo::default(),
            content: ContentMeasurer::default(),
        }
    }

    /// Applies the content guard to one candidate edge.
    pub(crate) fn admits(&mut self, pair: &CandidatePair, fingerprints: &[Fingerprint]) -> bool {
        let Some((left, right)) = endpoint_pair(fingerprints, pair.left, pair.right) else {
            return false;
        };
        let verdict = gate_verdict(pair, left, right, self);
        log_gate_verdict(left, right, &verdict);
        verdict.admitted()
    }

    /// Distinct endpoints the gate's memos hold facts for
    /// ([FUSED-CONTENT-GATE-MEMO-SPARSE]).
    #[cfg(test)]
    fn memo_endpoints(&self) -> std::collections::BTreeSet<usize> {
        self.authored_scope
            .held()
            .chain(self.literal_bound.held())
            .collect()
    }

    /// The frontier memo, for work-count tests ([FUSED-CONTENT-GATE-MEMO]).
    #[cfg(test)]
    fn content(&self) -> &ContentMeasurer {
        &self.content
    }
}

/// Decides one candidate edge's route through the content guard.
fn gate_verdict<L: BuildHasher>(
    pair: &CandidatePair,
    left: &Fingerprint,
    right: &Fingerprint,
    gate: &mut PairGate<'_, L>,
) -> GateVerdict {
    if embedding_needs_role_guard(pair)
        && is_embedding_role_mismatch(
            left,
            right,
            gate.shared.sources,
            gate.shared.languages,
            gate.shared.cache,
        )
    {
        return GateVerdict::RoleMismatch;
    }
    if gate
        .authored_scope
        .one_to_many(pair, left, right, &gate.shared.scopes)
    {
        return GateVerdict::AuthoredScopeMismatch;
    }
    // [FUSED-SHARED-SUBTREE-ECHO] A token echo of an exact function plus
    // scraps is a wider view of that function, not a second clone.
    if lsh_only_pair_needs_content(pair, left, right)
        && gate
            .shared
            .anchors
            .wraps_within(left, right, SHARED_SUBTREE_MIN_NODE_COUNT)
    {
        return GateVerdict::ContainerEcho;
    }
    if gate.literal_bound.refuses(pair, left, right, gate.shared) {
        return GateVerdict::LiteralBound;
    }
    if !content_is_required(pair, left, right) {
        return GateVerdict::NotRequired;
    }
    let content_pair = gate.content.pair(
        (left, right),
        &gate.shared.tree_index,
        gate.shared.sources,
        gate.shared.languages,
    );
    let floor = content_floor(pair, left, right);
    if left.hash == right.hash
        && content_pair.exact_frontier_match(gate.shared.sources)
        && EXACT_CONTENT_AGREEMENT >= floor
    {
        return GateVerdict::ExactFrontier { floor };
    }
    let interior = gate.shared.scopes.enclosing(left).is_some()
        && gate.shared.scopes.enclosing(right).is_some();
    let evidence = content_pair.gate(
        gate.shared.sources,
        PairScope {
            same_file: left.file_id == right.file_id,
            interior,
            core: false,
        },
        floor,
    );
    GateVerdict::Measured {
        verified_async_core: async_core_satisfies_content(
            pair.shared_subtree_overlap,
            pair.score.token_jaccard,
            pair.verified_async_core,
            &evidence,
        ),
        evidence: Box::new(evidence),
        floor,
    }
}

/// A measured near-miss with an Async call edit may use its proven aligned
/// core when an inserted argument dilutes whole-endpoint key-set agreement.
pub(crate) fn async_core_satisfies_content(
    overlap: f64,
    token_jaccard: f64,
    verified_async_core: bool,
    whole: &ContentEvidence,
) -> bool {
    verified_async_core
        && whole.measured
        && overlap >= FUSED_THRESHOLD
        && token_jaccard >= SATURATING_TOKEN_FLOOR
        && whole.clears_contradiction()
}

/// Records one content verdict so a surprising admission or refusal is
/// traceable without re-running the pipeline. Byte offsets and counts
/// only — never source text ([PRINCIPLES-LOGGING]).
fn log_gate_verdict(left: &Fingerprint, right: &Fingerprint, verdict: &GateVerdict) {
    let (agreement, rename, consistent_rename, floor) = match verdict {
        GateVerdict::Measured {
            evidence, floor, ..
        } => (
            Some(evidence.agreement),
            Some(evidence.rename_consistency),
            Some(evidence.consistent_rename),
            Some(*floor),
        ),
        GateVerdict::ExactFrontier { floor } => {
            (Some(EXACT_CONTENT_AGREEMENT), None, None, Some(*floor))
        }
        _ => (None, None, None, None),
    };
    tracing::trace!(
        route = verdict.route(),
        left_file = ?left.file_id,
        left_start = left.byte_range.start,
        left_end = left.byte_range.end,
        left_nodes = left.node_count,
        right_file = ?right.file_id,
        right_start = right.byte_range.start,
        right_end = right.byte_range.end,
        right_nodes = right.node_count,
        agreement = ?agreement,
        rename = ?rename,
        consistent_rename = ?consistent_rename,
        floor = ?floor,
        admitted = verdict.admitted(),
        "content gate verdict",
    );
}

/// Whether this pair needs embedding evidence rather than structural or
/// token evidence to clear its configured pair-specific admission floor.
fn embedding_needs_role_guard(pair: &CandidatePair) -> bool {
    pair.score.embedding_cos >= EMBEDDING_SUPPORT_FLOOR
        && pair.score.structural < pair.fused_min_score
        && pair.score.token_jaccard < pair.fused_min_score
}

/// Whether saturated normalised evidence lacks an independent semantic route.
///
/// A token-carried pair is always measured: its token echo is its whole
/// case, and the rescue pass has aligned its subtrees only to decide
/// which floor that echo must clear ([`content_floor`]), never to excuse
/// it from the guard. Without this, a pair whose measured overlap sat
/// between the rescue floor and saturation — an interface against the
/// `export` statement wrapping its renamed twin — passed with no content
/// evidence at all (`ts-interfaces`).
fn content_is_required(pair: &CandidatePair, left: &Fingerprint, right: &Fingerprint) -> bool {
    pair.score.embedding_cos < EMBEDDING_SUPPORT_FLOOR
        && (left.hash == right.hash
            || pair.score.structural >= SHAPE_IDENTICAL_FLOOR
            || pair.shared_subtree_overlap >= SHAPE_IDENTICAL_FLOOR
            || pair.score.token_jaccard >= SATURATING_TOKEN_FLOOR
            || token_carried(pair)
            || lsh_only_pair_needs_content(pair, left, right))
}

/// Whether an unanchored LSH-only pair needs authored-content corroboration.
///
/// Its token score has already met the strict LSH-only floor, but that is
/// still normalised evidence. Without a Merkle anchor, embedding support, or
/// shared-subtree rescue, raw content is the pair-local discriminator.
fn lsh_only_pair_needs_content(
    pair: &CandidatePair,
    left: &Fingerprint,
    right: &Fingerprint,
) -> bool {
    left.hash != right.hash
        && pair.score.embedding_cos < EMBEDDING_SUPPORT_FLOOR
        && pair.shared_subtree_overlap < SHARED_SUBTREE_MIN_OVERLAP
        && pair.score.token_jaccard >= LSH_ONLY_MIN_JACCARD
}

/// Route-specific content floor for this exact pair.
///
/// A same-file pair pays the same support floor as a cross-file pair
/// ([FUSED-CONTENT-GATE]): two methods copied within one file measure
/// no differently from two copied across files, and a same-file
/// sibling family is the forwarding proof's question
/// ([RANK-STRUCTURAL-ONLY-FORWARDING]), answered by where each call
/// goes — not by an admission floor, which the REST settings family
/// clears in the same 0.7–0.85 band a two-literal copy occupies.
///
/// An unanchored LSH-only pair pays the promote floor in every scope:
/// with no structural anchor, no embedding support, and no
/// shared-subtree alignment, the token echo is its whole case, and a
/// token echo must be corroborated more strongly before it may weld
/// two views into one closure. The whole-file-against-interior-window
/// pairs of the #339 corpus ride exactly this route at cross-file
/// support strength and manufacture mixed-extent clusters.
fn content_floor(pair: &CandidatePair, left: &Fingerprint, right: &Fingerprint) -> f64 {
    if lsh_only_pair_needs_content(pair, left, right) {
        CONTENT_PROMOTE_FLOOR
    } else {
        CONTENT_SUPPORT_FLOOR
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::apply_pair_content_gate;
    use crate::{
        ast::ByteRange,
        cluster_filters::ParseCache,
        fingerprint::Fingerprint,
        pair::{CandidatePair, PairScore},
        state::{FileId, FileRegistry},
    };

    const PYTHON: &str = "python";
    const RUST: &str = "rust";
    const TYPE_SOURCE: &str = "struct RequestEnvelope { id: u64 }\n";
    const FUNCTION_SOURCE: &str = "fn build_request(id: u64) -> u64 { id }\n";
    const EMBEDDING_MEGA_TYPE_SOURCE: &str = "class TestSandboxEmbodiedLiveEditHttp:\n    async def test_api_file_patch_is_observable_in_next_chat_turn(self, client):\n        assert client\n";
    const EMBEDDING_MEGA_FUNCTION_SOURCE: &str = "async def test_workspace_status(client, workspace):\n    response = await client.get('/status')\n    assert response.status_code == 200\n";
    const EMBEDDING_EVIDENCE: f64 = 0.90;
    const NODE_COUNT: usize = 40;

    #[test]
    fn embedding_role_mismatch_is_rejected_before_closure() {
        let survivors = surviving_role_pairs(RUST, TYPE_SOURCE, FUNCTION_SOURCE);
        assert_eq!(
            survivors, 0,
            "a type/function pair carried only by embedding evidence must not reach closure"
        );
    }

    #[test]
    fn embedding_same_role_pair_reaches_closure() {
        let survivors = surviving_role_pairs(RUST, FUNCTION_SOURCE, FUNCTION_SOURCE);
        assert_eq!(
            survivors, 1,
            "the role guard must not reject two function endpoints"
        );
    }

    /// [CLONE-NOISE-EMBEDDING-ROLE-MISMATCH] A topic-similar class/function
    /// edge may not weld an unrelated embedding-discovered component.
    #[test]
    fn embedding_mega_class_function_edge_is_rejected_before_closure() {
        let survivors = surviving_role_pairs(
            PYTHON,
            EMBEDDING_MEGA_TYPE_SOURCE,
            EMBEDDING_MEGA_FUNCTION_SOURCE,
        );
        assert_eq!(
            survivors, 0,
            "a class/function edge must be rejected before it can form an embedding component"
        );
    }

    fn surviving_role_pairs(language: &'static str, left: &str, right: &str) -> usize {
        let (fingerprints, sources, languages) = role_fixture(language, left, right);
        let mut pairs = vec![embedding_pair()];
        assert_eq!(
            pairs.len(),
            1,
            "the fixture must begin with one candidate edge"
        );
        apply_pair_content_gate(
            &mut pairs,
            &fingerprints,
            &[],
            &sources,
            &languages,
            &ParseCache::new(),
            &|_| None,
        );
        pairs.len()
    }

    /// Fixture corpus for the role-gate unit test: fingerprints, sources
    /// and languages, in that order.
    type RoleCorpus = (
        Vec<Fingerprint>,
        HashMap<FileId, Vec<u8>>,
        HashMap<FileId, &'static str>,
    );

    fn role_fixture(language: &'static str, left_source: &str, right_source: &str) -> RoleCorpus {
        let mut registry = FileRegistry::new();
        let left = registry.register("left.rs".into());
        let right = registry.register("right.rs".into());
        let fingerprints = vec![
            fingerprint(left, left_source.len()),
            fingerprint(right, right_source.len()),
        ];
        let sources = HashMap::from([
            (left, left_source.as_bytes().to_vec()),
            (right, right_source.as_bytes().to_vec()),
        ]);
        let languages = HashMap::from([(left, language), (right, language)]);
        (fingerprints, sources, languages)
    }

    fn fingerprint(file_id: FileId, end: usize) -> Fingerprint {
        Fingerprint {
            hash: [u8::try_from(end).unwrap_or(u8::MAX); 32],
            file_id,
            byte_range: ByteRange { start: 0, end },
            node_count: NODE_COUNT,
        }
    }

    fn embedding_pair() -> CandidatePair {
        CandidatePair {
            left: 0,
            right: 1,
            endpoint_node_counts: (NODE_COUNT, NODE_COUNT),
            lsh_only_node_floor: NODE_COUNT,
            lsh_only_min_jaccard: 0.0,
            fused_min_score: 0.85,
            shared_subtree_overlap: 0.0,
            verified_async_core: false,
            score: PairScore {
                structural: 0.0,
                token_jaccard: 0.0,
                embedding_cos: EMBEDDING_EVIDENCE,
            },
        }
    }
}

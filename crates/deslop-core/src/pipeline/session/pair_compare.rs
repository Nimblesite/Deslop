//! Explicit endpoint-to-endpoint evidence measurement ([FUSED-PAIR-SIGNALS]).

use std::{collections::hash_map::RandomState, sync::Arc};

use super::PipelineSession;
use crate::{
    ast::NormalizedNode,
    buckets::{CONTENT_PROMOTE_FLOOR, CONTENT_SUPPORT_FLOOR},
    content::{ContentContradiction, ContentMeasurer, PairScope, SharedContentMemo},
    embedding::{cosine_similarity, EmbeddingProvider},
    error::CoreError,
    lsh::estimate_jaccard,
    overlap::{OverlapMeasurer, RescueContext, SharedExactMemo, SharedFactsMemo},
    pair::{
        CandidatePair, PairScore, EMBEDDING_SUPPORT_FLOOR, LSH_ONLY_MIN_JACCARD,
        SHARED_SUBTREE_MIN_OVERLAP,
    },
    report::{ContentMeasurement, PairComparison, PairComparisonParams, PairEvidence},
};

/// An explicit comparison measures the whole endpoints the caller named,
/// never the interior-window scope ([FUSED-PAIR-SIGNALS]).
const WHOLE_ENDPOINTS: bool = false;

mod admission;
use admission::AdmissionFacts;
mod cluster_kind;
pub(crate) use cluster_kind::ClusterKindMeasurer;
mod comment_free;
use comment_free::CommentSpans;
mod core_need;
mod endpoints;
use endpoints::{ResolvedEndpoint, ResolvedPair};
mod text_identity;
pub(super) use text_identity::same_source_bytes_and_language;
use text_identity::SourceIdentity;

impl PipelineSession {
    /// Recomputes evidence for exactly the two requested occurrences.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::SamePairEndpoint`] for a repeated endpoint,
    /// [`CoreError::UnknownPairEndpoint`] when either range is absent from
    /// this generation, and [`CoreError::Embedding`] when an active provider
    /// returns invalid evidence.
    pub fn compare_pair(
        &self,
        params: &PairComparisonParams,
        provider: Option<&dyn EmbeddingProvider>,
    ) -> Result<PairComparison, CoreError> {
        if params.left == params.right {
            return Err(CoreError::SamePairEndpoint);
        }
        let joined = self.joined_runs(params)?;
        let pair = self.resolve_pair(params, &joined)?;
        let evidence = self.measure_pair(&pair, provider)?;
        Ok(PairComparison {
            left: params.left.clone(),
            right: params.right.clone(),
            evidence,
        })
    }

    /// [FUSED-CONTENT-GATE-LITERAL-BOUND] Whether a literal-carried
    /// endpoint is paired with different text.
    fn literal_bound_differs(&self, pair: &ResolvedPair<'_>, axes: &mut PairAxes<'_>) -> bool {
        crate::content::literal_bound::carried_text_differs(
            axes.overlap.heaviest_literal(pair.left.fingerprint),
            axes.overlap.heaviest_literal(pair.right.fingerprint),
            &self.sources,
        )
    }

    /// Measures every pair-owned axis and applies the admission algebra.
    fn measure_pair(
        &self,
        pair: &ResolvedPair<'_>,
        provider: Option<&dyn EmbeddingProvider>,
    ) -> Result<PairEvidence, CoreError> {
        let trees = self.trees_for_pair(pair)?;
        let mut axes = PairAxes::new(&trees, self, self.comparison_anchor_pairs());
        let embedding_cos = self.embedding_cos(pair, provider)?;
        let measurements = self.measure_axes(pair, &mut axes, embedding_cos, WHOLE_ENDPOINTS);
        Ok(self.build_evidence(pair, measurements))
    }

    /// [FUSED-SHARED-SUBTREE] Explicit comparisons use discovery's
    /// exact-copy anchors, discovering them only before the first render.
    fn comparison_anchor_pairs(&self) -> &[CandidatePair] {
        let fingerprints = self.store.fingerprints();
        self.store.anchors().get_or_discover(fingerprints, || {
            let signatures = self.store.signatures();
            crate::pair::candidate_pairs_for_language_policy(
                fingerprints,
                &signatures,
                &crate::lsh::BandCollisionSource::new(&signatures),
                &[],
                None,
                &self.file_languages,
                self.exclusion.allows_cross_language_comparison(),
            )
        })
    }

    /// Measures structural, token, and raw-content evidence beside the
    /// caller-supplied embedding cosine. The explicit comparison asks a
    /// provider for the cosine; the cluster fold reads the one the
    /// embedding pass already measured ([CLONE-KIND-FOLD]). `interior`
    /// is the content scope of two windows strictly inside a function
    /// ([FUSED-CONTENT-GATE-INTERIOR]), which only a span admitted here
    /// rather than at discovery pays.
    fn measure_axes(
        &self,
        pair: &ResolvedPair<'_>,
        axes: &mut PairAxes<'_>,
        embedding_cos: f64,
        interior: bool,
    ) -> Measurements {
        self.measure_axes_impl(pair, axes, embedding_cos, interior, true)
    }

    /// Kind-classification twin of [`Self::measure_axes`] that skips rename
    /// axes and literal-share computation when whole-pair agreement and
    /// contradiction already fix the exact [`crate::buckets::ClusterKind`].
    fn measure_axes_for_kind(
        &self,
        pair: &ResolvedPair<'_>,
        axes: &mut PairAxes<'_>,
        embedding_cos: f64,
        interior: bool,
    ) -> Measurements {
        self.measure_axes_impl(pair, axes, embedding_cos, interior, false)
    }

    /// Shared pair-axis measurement for explicit evidence (`full = true`) and
    /// cluster-kind folding (`full = false`).
    fn measure_axes_impl(
        &self,
        pair: &ResolvedPair<'_>,
        axes: &mut PairAxes<'_>,
        embedding_cos: f64,
        interior: bool,
        full: bool,
    ) -> Measurements {
        let merkle_equal = pair.left.fingerprint.hash == pair.right.fingerprint.hash;
        let text = pair.text_identity(&self.sources);
        let structural = axes
            .overlap
            .overlap(pair.left.fingerprint, pair.right.fingerprint);
        let token_jaccard = self.token_jaccard(pair, merkle_equal, &axes.shared.trees);
        let content_pair = axes.content.pair(
            (pair.left.fingerprint, pair.right.fingerprint),
            &axes.shared.trees,
            &self.sources,
            &self.file_languages,
        );
        let scope = PairScope {
            same_file: !pair.cross_file(),
            interior,
            core: false,
        };
        let content = if full {
            content_pair.whole(&self.sources, scope)
        } else {
            let routing = self.exclusion.routing();
            let embedding_supports = embedding_cos >= EMBEDDING_SUPPORT_FLOOR;
            let decisive_floor = (structural >= routing.nearly_identical_min_shape).then(|| {
                let content_floor = if !merkle_equal
                    && !embedding_supports
                    && structural < SHARED_SUBTREE_MIN_OVERLAP
                    && token_jaccard >= LSH_ONLY_MIN_JACCARD
                {
                    CONTENT_PROMOTE_FLOOR
                } else {
                    CONTENT_SUPPORT_FLOOR
                };
                content_floor.max(routing.nearly_identical_min_content)
            });
            content_pair.whole_for_kind(
                &self.sources,
                scope,
                decisive_floor,
                routing.shape_only_max_content,
                embedding_supports,
            )
        };
        // [CLONE-BUCKETS-IDENTICAL] Same shape, same names and literals,
        // different text: the difference may sit wholly inside comments.
        let text = if !text.identical && merkle_equal && content.exact {
            text.identical_when(axes.shared.comments.same_code(
                self,
                pair.left.fingerprint,
                pair.right.fingerprint,
            ))
        } else {
            text
        };
        let mut measured = Measurements {
            score: PairScore {
                structural,
                token_jaccard,
                embedding_cos,
            },
            content,
            core: CoreCopy::Absent,
            rescue_scope: axes.shared.rescue.allows_rescue(
                pair.left.fingerprint,
                pair.right.fingerprint,
                structural,
            ),
            merkle_equal,
            text,
            literal_bound: self.literal_bound_differs(pair, axes),
        };
        let smaller_nodes = pair
            .left
            .fingerprint
            .node_count
            .min(pair.right.fingerprint.node_count);
        let preliminary = AdmissionFacts::from(self, pair, measured);
        let category_without_core = preliminary.classification(measured);
        if core_need::required(
            measured,
            smaller_nodes,
            preliminary.admitted,
            category_without_core,
        ) {
            measured.core = core_need::verdict(self, pair, axes, &content_pair, measured, interior);
        }
        measured
    }

    /// Estimates token Jaccard, applying the pair-local Merkle correction.
    fn token_jaccard(
        &self,
        pair: &ResolvedPair<'_>,
        merkle_equal: bool,
        trees: &dyn crate::ast::TreeSource,
    ) -> f64 {
        if merkle_equal {
            return 1.0;
        }
        if pair.cross_language(&self.file_languages) {
            return self.cross_language_jaccard(pair, trees);
        }
        let signatures = self.store.signatures();
        pair.left
            .signature(&signatures)
            .zip(pair.right.signature(&signatures))
            .map_or(0.0, |(left, right)| estimate_jaccard(left, right))
    }

    /// [CONFIG-CROSS-LANGUAGE] Uses discovery's alias signatures for the same endpoints.
    fn cross_language_jaccard(
        &self,
        pair: &ResolvedPair<'_>,
        trees: &dyn crate::ast::TreeSource,
    ) -> f64 {
        let signature = |endpoint: ResolvedEndpoint<'_>| {
            super::super::signatures::cross_language_signature(
                endpoint.fingerprint,
                trees,
                self.file_languages
                    .get(&endpoint.fingerprint.file_id)
                    .copied(),
            )
        };
        estimate_jaccard(&signature(pair.left), &signature(pair.right))
    }

    /// Measures cosine for the two exact source slices when embeddings are active.
    fn embedding_cos(
        &self,
        pair: &ResolvedPair<'_>,
        provider: Option<&dyn EmbeddingProvider>,
    ) -> Result<f64, CoreError> {
        let Some(provider) = provider else {
            return Ok(0.0);
        };
        let snippets = pair.snippets(&self.sources);
        if snippets
            .iter()
            .any(|snippet| snippet.chars().count() > provider.max_input_chars())
        {
            return Ok(0.0);
        }
        let vectors = provider
            .embed_batch(&snippets)
            .map_err(|error| CoreError::Embedding {
                message: error.to_string(),
            })?;
        valid_cosine(provider, &vectors)
    }

    /// Parses each distinct endpoint file once for overlap and content evidence.
    fn trees_for_pair(&self, pair: &ResolvedPair<'_>) -> Result<Vec<NormalizedNode>, CoreError> {
        let mut file_ids = vec![pair.left.fingerprint.file_id];
        if pair.right.fingerprint.file_id != pair.left.fingerprint.file_id {
            file_ids.push(pair.right.fingerprint.file_id);
        }
        file_ids
            .into_iter()
            .map(|file_id| self.parse_tree(file_id))
            .collect()
    }

    /// Re-parses one held source using its registered language parser.
    fn parse_tree(&self, file_id: crate::state::FileId) -> Result<NormalizedNode, CoreError> {
        let source = self.sources.get(&file_id).map_or_default(Vec::as_slice);
        let language = self
            .file_languages
            .get(&file_id)
            .copied()
            .unwrap_or("unknown");
        let parser = self.parsers.iter().find(|parser| parser.id() == language);
        parser
            .ok_or(CoreError::ParseFailed { language })?
            .parse_and_normalize(source, file_id)
    }

    /// Converts measured axes into the public admission response.
    fn build_evidence(&self, pair: &ResolvedPair<'_>, measured: Measurements) -> PairEvidence {
        let facts = AdmissionFacts::from(self, pair, measured);
        let classification = facts.classification(measured);
        PairEvidence {
            structural: measured.score.structural,
            token_jaccard: measured.score.token_jaccard,
            embedding_cos: measured.score.embedding_cos,
            agreement: measured.content.agreement,
            content_measurement: if measured.content.measured {
                ContentMeasurement::Measured
            } else {
                ContentMeasurement::Unmeasured
            },
            rename_consistency: measured.content.rename_consistency,
            literal_fraction: measured.content.literal_fraction,
            text_identity: measured.text.raw,
            fused_score: measured.score.bounded_fused(),
            content_required: facts.content_required,
            content_ok: facts.content_ok,
            admitted: facts.admitted,
            classification,
            explanation: facts.explanation(classification),
        }
    }
}

/// The corpus-backed measurers one pair measurement reads: the memoising
/// structural overlap measurer and the per-file tree index the content
/// axes walk. Built once per explicit comparison over its two trees, and
/// once per render over the whole population for the cluster fold.
struct PairAxes<'corpus> {
    /// Structural overlap, memoised per structural pair.
    overlap: OverlapMeasurer<'corpus>,
    /// Exact-fingerprint frontiers reused across pair comparisons.
    content: ContentMeasurer,
    /// The read-only index every memo set measures against.
    shared: Arc<AxesShared<'corpus>>,
}

/// The read-only half of the pair axes: the per-file tree index and the
/// rescue scope context, built once over the whole population and shared
/// by every worker of the cluster fold, whose memos are per worker.
pub(super) struct AxesShared<'corpus> {
    /// `FileId → normalised root` for the content axes.
    trees: &'corpus dyn crate::ast::TreeSource,
    /// Original candidate anchors preserve rescue scope and container checks.
    rescue: RescueContext<'corpus, RandomState, RandomState>,
    /// Each file's comment extents ([CLONE-BUCKETS-IDENTICAL]).
    comments: CommentSpans,
}

impl<'corpus> AxesShared<'corpus> {
    /// Indexes `trees` and the candidate anchors once.
    pub(super) fn new(
        trees: &'corpus dyn crate::ast::TreeSource,
        session: &'corpus PipelineSession,
        pairs: &[CandidatePair],
    ) -> Self {
        Self::with_rescue(
            trees,
            RescueContext::new(
                pairs,
                session.store.fingerprints(),
                trees,
                &session.sources,
                &session.file_languages,
                usize::try_from(session.min_nodes).unwrap_or(usize::MAX),
            ),
        )
    }

    /// Indexes `trees` around a `rescue` context already built.
    pub(super) fn with_rescue(
        trees: &'corpus dyn crate::ast::TreeSource,
        rescue: RescueContext<'corpus, RandomState, RandomState>,
    ) -> Self {
        Self {
            trees,
            rescue,
            comments: CommentSpans::default(),
        }
    }
}

impl<'corpus> PairAxes<'corpus> {
    /// Indexes `trees` for every measurement that follows.
    fn new(
        trees: &'corpus dyn crate::ast::TreeSource,
        session: &'corpus PipelineSession,
        pairs: &[CandidatePair],
    ) -> Self {
        Self::fresh(
            trees,
            Arc::new(AxesShared::new(trees, session, pairs)),
            SharedExactMemo::default(),
        )
    }

    /// Empty memos over an index already built: one set per worker.
    fn fresh(
        trees: &'corpus dyn crate::ast::TreeSource,
        shared: Arc<AxesShared<'corpus>>,
        shared_exact: SharedExactMemo,
    ) -> Self {
        Self {
            overlap: OverlapMeasurer::with_shared_exact(trees, shared_exact),
            content: ContentMeasurer::default(),
            shared,
        }
    }

    /// Fresh worker memos sharing read-only pre-warmed content frontiers,
    /// endpoint facts, and rescued exact alignments (zero `HashMap` cloning).
    fn with_shared_fold(
        trees: &'corpus dyn crate::ast::TreeSource,
        shared: Arc<AxesShared<'corpus>>,
        shared_content: SharedContentMemo,
        shared_facts: SharedFactsMemo,
        shared_exact: SharedExactMemo,
    ) -> Self {
        Self {
            overlap: OverlapMeasurer::with_shared_fold(trees, shared_facts, shared_exact),
            content: ContentMeasurer::with_shared(shared_content),
            shared,
        }
    }
}

/// Pair axes and raw-content populations before admission gates.
#[derive(Clone, Copy)]
struct Measurements {
    /// Three bounded shape/semantic axes.
    score: PairScore,
    /// Keep the complete measured content, including rename proof and missing evidence.
    content: crate::content::ContentEvidence,
    /// [FUSED-SHARED-SUBTREE-CORE] Whether the aligned core is a copy,
    /// including the bounded Async-suffix call-edit case.
    core: CoreCopy,
    /// Scope and container checks measured by the original rescue implementation.
    rescue_scope: bool,
    /// Exact Merkle identity.
    merkle_equal: bool,
    /// How far the two raw source ranges are the same text.
    text: SourceIdentity,
    /// [FUSED-CONTENT-GATE-LITERAL-BOUND] One literal carries an endpoint
    /// and the two texts differ.
    literal_bound: bool,
}

/// A copied core may additionally prove a bounded async call-selector edit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CoreCopy {
    /// No copied aligned core was measured.
    Absent,
    /// The core is a copy without an async selector edit.
    Copied,
    /// The copied core contains a measured async selector edit.
    AsyncEdited,
}

impl CoreCopy {
    /// Builds only valid states from the shared core verdict.
    fn from(copy: bool, contradiction: ContentContradiction) -> Self {
        match (copy, contradiction) {
            (false, _) => Self::Absent,
            (true, ContentContradiction::CallTargetAsyncEdit) => Self::AsyncEdited,
            (true, _) => Self::Copied,
        }
    }

    /// Whether the aligned core passed the shared content rule.
    fn is_copy(self) -> bool {
        self != Self::Absent
    }

    /// Whether that passing core also proved the bounded async edit.
    fn has_async_edit(self) -> bool {
        self == Self::AsyncEdited
    }
}

/// Validates two provider vectors and measures their canonical cosine.
fn valid_cosine(provider: &dyn EmbeddingProvider, vectors: &[Vec<f32>]) -> Result<f64, CoreError> {
    let dimensions = provider.spec().dimensions;
    let [left, right] = vectors else {
        return Err(CoreError::Embedding {
            message: "pair comparison provider returned invalid vectors".to_owned(),
        });
    };
    let valid = [left, right].into_iter().all(|vector| {
        vector.len() == dimensions && vector.iter().all(|component| component.is_finite())
    });
    if valid {
        return Ok(cosine_similarity(left, right));
    }
    Err(CoreError::Embedding {
        message: "pair comparison provider returned invalid vectors".to_owned(),
    })
}

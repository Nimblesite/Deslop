//! [CLONE-KIND-FOLD] Groups established copies separately from informational matches.
//! Each relation uses the shared pair measurement and recorded embedding evidence.
//! Rejected comparisons do not become Similar, and unrelated members cannot hide copies.

use std::{
    collections::{hash_map::RandomState, HashMap, HashSet},
    sync::{Arc, Mutex, PoisonError},
};

use super::{
    same_source_bytes_and_language, AdmissionFacts, AxesShared, Measurements, PairAxes,
    ResolvedEndpoint, ResolvedPair,
};
use crate::{
    buckets::ClusterKind,
    cluster::{scope::DeclarationScopes, ClusterKindJudge},
    content::{ContentMeasurer, SharedContentMemo},
    embedding::pairs::EmbeddingPair,
    fingerprint::Fingerprint,
    overlap::{OverlapMeasurer, RescueContext, SharedFactsMemo},
    pair::{
        CandidatePair, CROSS_LANGUAGE_MIN_JACCARD, FUSED_THRESHOLD, SHARED_SUBTREE_MIN_JACCARD,
        SHARED_SUBTREE_MIN_OVERLAP,
    },
    pipeline::PipelineSession,
};

/// The embedding cosine of a pair the embedding pass never measured: the
/// axis contributes nothing, exactly as it did at admission.
const UNMEASURED_COSINE: f64 = 0.0;
/// Most pair classifications retained across a render's folds.
const PAIR_KIND_MEMO_MAX: usize = 16_384;
/// Reused verdicts retained when a full memo rotates.
const PAIR_KIND_MEMO_HOT_MAX: usize = 4_096;
/// Cluster member count past which a single fold's pairs outgrow [`PAIR_KIND_MEMO_MAX`],
/// so bypassing the shared pair mutex avoids millions of wasted locks and rotations.
const GROUP_MEMO_BYPASS_MEMBERS: usize = 128;

/// Exact ordered-index verdicts, including pairs that cannot be classified.
#[derive(Default)]
struct PairKindMemo {
    /// The rendered corpus owns stable flat indices for this memo's lifetime.
    decisions: HashMap<(usize, usize), Option<ClusterKind>>,
    /// Hits since the last rotation; cold verdicts can be evicted first.
    reused: HashSet<(usize, usize)>,
}

#[cfg(test)]
#[path = "cluster_kind/tests.rs"]
mod partition_tests;

#[cfg(test)]
#[path = "cluster_kind/rescue_cache_tests.rs"]
mod rescue_cache_tests;

#[cfg(test)]
#[path = "cluster_kind/verdict_tests.rs"]
mod verdict_tests;

/// A memo miss is distinct from a measured pair without a clone kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PairKindLookup {
    /// This ordered pair has not been classified.
    Unseen,
    /// The measured pair's kind, or a recorded rejection.
    Seen(Option<ClusterKind>),
}

impl PairKindMemo {
    /// Returns a saved verdict, distinguishing a rejected pair from a miss.
    fn get(&mut self, key: (usize, usize)) -> PairKindLookup {
        let verdict = self.decisions.get(&key).copied();
        if verdict.is_some() && self.reused.len() < PAIR_KIND_MEMO_HOT_MAX {
            let _inserted = self.reused.insert(key);
        }
        verdict.map_or(PairKindLookup::Unseen, PairKindLookup::Seen)
    }

    /// Rotates at capacity, preserving bounded reused verdicts.
    fn remember(&mut self, key: (usize, usize), kind: Option<ClusterKind>) {
        if self.decisions.len() >= PAIR_KIND_MEMO_MAX {
            self.decisions
                .retain(|pair, _kind| self.reused.contains(pair));
            self.reused.clear();
        }
        let _previous = self.decisions.insert(key, kind);
    }

    /// Number of retained verdicts for the bounded-memory test.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.decisions.len()
    }
}

/// A byte-proven identical clone when its authored frontiers also match.
fn exact_text_kind(
    left: &Fingerprint,
    right: &Fingerprint,
    sources: &HashMap<crate::state::FileId, Vec<u8>>,
    languages: &HashMap<crate::state::FileId, &'static str>,
    same_frontier: impl FnOnce() -> bool,
) -> Option<ClusterKind> {
    (left.hash == right.hash
        && same_source_bytes_and_language(left, right, sources, languages)
        && same_frontier())
    .then_some(ClusterKind::Identical)
}

/// Measures cluster kinds over one render's corpus ([CLONE-KIND-FOLD]).
pub(crate) struct ClusterKindMeasurer<'corpus> {
    /// The session whose corpus, signatures, sources and policy the
    /// pair measurement reads.
    session: &'corpus PipelineSession,
    /// Every live fingerprint, flat, in corpus order — the slice the
    /// cluster build indexes members into.
    fingerprints: &'corpus [Fingerprint],
    /// The tree index and rescue context every worker's memos read.
    shared: Arc<AxesShared<'corpus>>,
    /// Normalised trees, for a worker's fresh overlap measurer.
    trees: &'corpus dyn crate::ast::TreeSource,
    /// Rescue alignments at or above the floor, as `(left, right,
    /// score)`, replayed into every fresh memo set so no worker repeats
    /// an alignment the rescue already ran ([FUSED-SHARED-SUBTREE-MEMO]).
    rescued: Vec<(usize, usize, f64)>,
    /// Idle memo sets. A measurement leases one and hands it back, so
    /// the fold's workers never queue behind a single measurer; a worker
    /// that finds the pool empty starts a fresh set.
    pool: Mutex<Vec<PairAxes<'corpus>>>,
    /// Repeat classifications across recovery, grouping, and ranking.
    kinds: Mutex<PairKindMemo>,
    /// The cosines the embedding pass measured, keyed `(lower, higher)`
    /// flat index, so the fold reads the same embedding evidence the
    /// admission did instead of re-embedding every member.
    embedding_cosines: HashMap<(usize, usize), f64>,
    /// Authored declarations per file: the interior-window content scope
    /// a span the corpus never fingerprinted is admitted under
    /// ([FUSED-CONTENT-GATE-INTERIOR]).
    scopes: DeclarationScopes<'corpus, RandomState>,
}

impl<'corpus> ClusterKindMeasurer<'corpus> {
    /// Prepares the fold over the render's trees and embedding pairs,
    /// measuring against the `rescue` context the render already built
    /// from `pairs`.
    pub(crate) fn new(
        session: &'corpus PipelineSession,
        fingerprints: &'corpus [Fingerprint],
        trees: &'corpus dyn crate::ast::TreeSource,
        embedding_pairs: &[EmbeddingPair],
        pairs: &[CandidatePair],
        rescue: RescueContext<'corpus, RandomState, RandomState>,
    ) -> Self {
        Self {
            session,
            fingerprints,
            shared: Arc::new(AxesShared::with_rescue(trees, rescue)),
            trees,
            rescued: rescued_exact_seed(pairs),
            pool: Mutex::new(Vec::new()),
            kinds: Mutex::new(PairKindMemo::default()),
            embedding_cosines: embedding_pairs
                .iter()
                .map(|pair| {
                    (
                        (pair.left.min(pair.right), pair.left.max(pair.right)),
                        pair.cosine,
                    )
                })
                .collect(),
            scopes: DeclarationScopes::new(trees, &session.file_languages),
        }
    }

    /// The content scope a pair is measured under. A member pair was
    /// admitted at discovery and is only classified here, over its whole
    /// endpoints; a span the corpus never fingerprinted is admitted here,
    /// so it pays the interior-window scope discovery applies to two
    /// windows strictly inside a function ([FUSED-CONTENT-GATE-INTERIOR]).
    fn interior(&self, pair: &ResolvedPair<'_>) -> bool {
        pair.left.index.is_none()
            && pair.right.index.is_none()
            && self.scopes.enclosing(pair.left.fingerprint).is_some()
            && self.scopes.enclosing(pair.right.fingerprint).is_some()
    }

    /// The flat-corpus endpoint at `index`, or `None` when the build
    /// handed an index outside the corpus — a defect, logged rather than
    /// hidden inside a wrong kind.
    fn endpoint(&self, index: usize) -> Option<ResolvedEndpoint<'corpus>> {
        let fingerprint = self.fingerprints.get(index);
        if fingerprint.is_none() {
            tracing::error!(index, "cluster member index outside the corpus");
        }
        fingerprint.map(|fingerprint| ResolvedEndpoint {
            index: Some(index),
            fingerprint,
        })
    }

    /// Classifies one `(canonical, member)` pair with the shared pair
    /// algebra and the embedding cosine recorded during the scan, on a
    /// memo set leased for this one pair.
    fn pair_kind(
        &self,
        canonical: ResolvedEndpoint<'_>,
        member: ResolvedEndpoint<'_>,
    ) -> Option<ClusterKind> {
        let mut axes = self.lease();
        let kind = self.pair_kind_with(canonical, member, &mut axes);
        self.release(axes);
        kind
    }

    /// [FUSED-SHARED-SUBTREE-MEMO] Classifies on the caller's memo set, so
    /// a fold keeps its members' endpoint views warm for every pair. Only
    /// an indexed pair has a verdict worth remembering: a span the corpus
    /// never fingerprinted is measured once and forgotten.
    fn pair_kind_with(
        &self,
        canonical: ResolvedEndpoint<'_>,
        member: ResolvedEndpoint<'_>,
        axes: &mut PairAxes<'corpus>,
    ) -> Option<ClusterKind> {
        let Some(key) = canonical.index.zip(member.index) else {
            return self.classify_pair(canonical, member, axes);
        };
        let lookup = self
            .kinds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key);
        if let PairKindLookup::Seen(known) = lookup {
            return known;
        }
        let kind = self.classify_pair(canonical, member, axes);
        self.kinds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remember(key, kind);
        kind
    }

    /// Classifies a cache miss through the shared pair algebra.
    fn classify_pair(
        &self,
        canonical: ResolvedEndpoint<'_>,
        member: ResolvedEndpoint<'_>,
        axes: &mut PairAxes<'corpus>,
    ) -> Option<ClusterKind> {
        let pair = ResolvedPair {
            left: canonical,
            right: member,
        };
        if let Some(kind) = self.exact_kind(&pair, axes) {
            return Some(kind);
        }
        let embedding_cos = self.embedding_cos(canonical.index, member.index);
        let measured = self.measured_kind_pair(&pair, embedding_cos, self.interior(&pair), axes)?;
        let facts = AdmissionFacts::from(self.session, &pair, measured);
        ClusterKind::from_pair(facts.classification(measured))
    }

    /// Equal whole bytes still require equal authored leaf boundaries.
    fn exact_kind(
        &self,
        pair: &ResolvedPair<'_>,
        axes: &mut PairAxes<'corpus>,
    ) -> Option<ClusterKind> {
        exact_text_kind(
            pair.left.fingerprint,
            pair.right.fingerprint,
            &self.session.sources,
            &self.session.file_languages,
            || {
                axes.content
                    .pair(
                        (pair.left.fingerprint, pair.right.fingerprint),
                        &axes.shared.trees,
                        &self.session.sources,
                        &self.session.file_languages,
                    )
                    .exact_frontier_match(&self.session.sources)
            },
        )
    }

    /// Reads the cosine already measured by the embedding pass; a span the
    /// pass never saw has none.
    fn embedding_cos(&self, left: Option<usize>, right: Option<usize>) -> f64 {
        left.zip(right)
            .and_then(|(left, right)| {
                self.embedding_cosines
                    .get(&(left.min(right), left.max(right)))
                    .copied()
            })
            .unwrap_or(UNMEASURED_COSINE)
    }

    /// [FUSED-SHARED-SUBTREE-BOUND] Skip an exact alignment only when a
    /// sound upper bound rules out both clone admission and information.
    fn measured_kind_pair(
        &self,
        pair: &ResolvedPair<'_>,
        cosine: f64,
        interior: bool,
        axes: &mut PairAxes<'corpus>,
    ) -> Option<Measurements> {
        (!self.ruled_out_by_overlap_bound(pair, axes, cosine)).then(|| {
            self.session
                .measure_axes_for_kind(pair, axes, cosine, interior)
        })
    }

    /// Takes an idle memo set, or starts a fresh one seeded with the
    /// rescue's exact alignments. [`Self::release`] hands it back; a set
    /// that is never released only costs the pool its reuse.
    fn lease(&self) -> PairAxes<'corpus> {
        let idle = self
            .pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        idle.unwrap_or_else(|| self.fresh_axes())
    }

    /// Returns a leased memo set for the next measurement to reuse.
    fn release(&self, axes: PairAxes<'corpus>) {
        self.pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(axes);
    }

    /// A memo set that already knows every alignment the rescue ran.
    fn fresh_axes(&self) -> PairAxes<'corpus> {
        let mut axes = PairAxes::fresh(self.trees, Arc::clone(&self.shared));
        self.seed_rescued(&mut axes);
        axes
    }

    /// A worker memo set sharing read-only pre-warmed content frontiers and
    /// endpoint facts alongside the rescue's exact alignments.
    fn fresh_axes_with_shared(
        &self,
        shared_content: SharedContentMemo,
        shared_facts: SharedFactsMemo,
    ) -> PairAxes<'corpus> {
        let mut axes = PairAxes::with_shared_fold(
            self.trees,
            Arc::clone(&self.shared),
            shared_content,
            shared_facts,
        );
        self.seed_rescued(&mut axes);
        axes
    }

    /// Replays rescue alignments into `axes` so workers never repeat them.
    fn seed_rescued(&self, axes: &mut PairAxes<'corpus>) {
        for &(left, right, score) in &self.rescued {
            if let Some((left, right)) = self
                .fingerprints
                .get(left)
                .zip(self.fingerprints.get(right))
            {
                axes.overlap.remember_rescued_exact(left, right, score);
            }
        }
    }

    /// A below-floor bound cannot rescue the pair or meet the configured
    /// shape-only floor. Only a token or embedding axis could still admit it.
    fn ruled_out_by_overlap_bound(
        &self,
        pair: &ResolvedPair<'_>,
        axes: &mut PairAxes<'corpus>,
        cosine: f64,
    ) -> bool {
        if pair.left.fingerprint.hash == pair.right.fingerprint.hash {
            return false;
        }
        let token = self.session.token_jaccard(pair, false, &axes.shared.trees);
        let threshold = self.admission_threshold(pair);
        if token >= threshold || cosine >= threshold {
            return false;
        }
        let floor = self.needed_overlap_floor(token);
        axes.overlap
            .bounded_overlap(pair.left.fingerprint, pair.right.fingerprint, floor)
            < floor
    }

    /// Rescue needs 0.75 only with corroborating tokens; otherwise the
    /// configured shape-only category is the sole remaining route.
    fn needed_overlap_floor(&self, token: f64) -> f64 {
        let shape_floor = self.session.exclusion.routing().nearly_identical_min_shape;
        if token >= SHARED_SUBTREE_MIN_JACCARD {
            SHARED_SUBTREE_MIN_OVERLAP.min(shape_floor)
        } else {
            shape_floor
        }
    }

    /// Explicit cross-language audits use a different admission floor.
    fn admission_threshold(&self, pair: &ResolvedPair<'_>) -> f64 {
        if pair.cross_language(&self.session.file_languages)
            && self.session.exclusion.allows_cross_language_comparison()
        {
            CROSS_LANGUAGE_MIN_JACCARD
        } else {
            FUSED_THRESHOLD
        }
    }
}

/// The rescue alignments worth replaying: only scores that cleared the
/// floor; lower scores may be bounds and are never valid answers for
/// ranked classification. `remember_rescued_exact` applies the exact
/// rule; this keeps the replay list to the pairs it can accept.
fn rescued_exact_seed(pairs: &[CandidatePair]) -> Vec<(usize, usize, f64)> {
    pairs
        .iter()
        .filter(|pair| pair.shared_subtree_overlap >= SHARED_SUBTREE_MIN_OVERLAP)
        .map(|pair| (pair.left, pair.right, pair.shared_subtree_overlap))
        .collect()
}

impl ClusterKindJudge for ClusterKindMeasurer<'_> {
    /// The weakest relation between the canonical member and any other.
    /// The fold starts from `Identical` — a member is identical to
    /// itself — and every other member can only weaken it.
    fn kind(&self, members: &[usize]) -> Option<ClusterKind> {
        let (canonical, rest) = members.split_first()?;
        let canonical = self.endpoint(*canonical)?;
        rest.iter().try_fold(ClusterKind::Identical, |kind, index| {
            let relation = self.pair_kind(canonical, self.endpoint(*index)?)?;
            Some(kind.weaker(relation))
        })
    }

    /// One memo set serves the whole fold, bounded by `ENDPOINT_MEMO_MAX_NODES`
    /// ([FUSED-SHARED-SUBTREE-MEMO]).
    fn groups(&self, members: &[usize]) -> Vec<(Vec<usize>, ClusterKind)> {
        self.groups_for(members, crate::buckets::GroupSide::All)
    }

    /// Like [`ClusterKindJudge::groups`] restricted to `side`.
    fn groups_for(
        &self,
        members: &[usize],
        side: crate::buckets::GroupSide,
    ) -> Vec<(Vec<usize>, ClusterKind)> {
        let mut axes = self.lease();
        let large_fold = members.len() > GROUP_MEMO_BYPASS_MEMBERS;
        let groups = crate::buckets::grouping::group_members_for(members, side, |left, right| {
            let (left_ep, right_ep) = (self.endpoint(left)?, self.endpoint(right)?);
            if large_fold {
                self.classify_pair(left_ep, right_ep, &mut axes)
            } else {
                self.pair_kind_with(left_ep, right_ep, &mut axes)
            }
        });
        self.release(axes);
        groups
    }

    /// Pre-warms one read-only node-mass-bounded snapshot of content frontiers
    /// and endpoint facts, then shards `grouping::measure` rows across the
    /// Step 1 worker pool without cloning `HashMap` storage per worker
    /// ([CLONE-KIND-FOLD], [PIPELINE-SHARD-PERSISTENT-POOL]).
    fn groups_parallel(
        &self,
        members: &[usize],
    ) -> Result<Vec<(Vec<usize>, ClusterKind)>, crate::CoreError> {
        self.groups_parallel_for(members, crate::buckets::GroupSide::All)
    }

    /// Like [`ClusterKindJudge::groups_parallel`] restricted to `side`.
    fn groups_parallel_for(
        &self,
        members: &[usize],
        side: crate::buckets::GroupSide,
    ) -> Result<Vec<(Vec<usize>, ClusterKind)>, crate::CoreError> {
        if members.len() <= GROUP_MEMO_BYPASS_MEMBERS {
            return Ok(self.groups_for(members, side));
        }
        let endpoints: Vec<&Fingerprint> = members
            .iter()
            .filter_map(|&idx| self.fingerprints.get(idx))
            .collect();
        let shared_content = ContentMeasurer::prewarm_shared(
            &endpoints,
            self.trees,
            &self.session.sources,
            &self.session.file_languages,
        );
        let shared_facts = OverlapMeasurer::prewarm_shared_facts(self.trees, &endpoints);
        crate::buckets::grouping::group_members_parallel(
            members,
            side,
            &|| self.fresh_axes_with_shared(shared_content.clone(), shared_facts.clone()),
            &|axes, left, right| {
                let (left_ep, right_ep) = (self.endpoint(left)?, self.endpoint(right)?);
                self.classify_pair(left_ep, right_ep, axes)
            },
        )
    }

    /// The same pair algebra over two spans the scan never indexed.
    fn span_kind(&self, left: &Fingerprint, right: &Fingerprint) -> Option<ClusterKind> {
        self.pair_kind(
            ResolvedEndpoint::unindexed(left),
            ResolvedEndpoint::unindexed(right),
        )
    }
}

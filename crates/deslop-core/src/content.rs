//! Pair-owned raw-content evidence ([FUSED-CONTENT-GATE]).

use std::{collections::HashMap, hash::BuildHasher};

/// Bounded endpoint-frontier reuse ([FUSED-CONTENT-GATE-MEMO]).
mod cache;
mod call_targets;
mod core_frontier;
mod frontier;
pub(crate) mod literal_bound;
pub(crate) mod recovery_keys;
mod rename;

pub(crate) use cache::{
    ContentMeasurer, ContentPair, SharedContentMemo, ENDPOINT_MEMO_MAX_NODES, SHARED_FOLD_MAX_NODES,
};
use core_frontier::joined_content;
use frontier::{
    frontiers_aligned, key_set_jaccard, member_count, operator_contradiction, positional_agreement,
    LiteralText, MemberContent, Population,
};

#[cfg(test)]
use frontier::member_content;

use crate::{fingerprint::Fingerprint, state::FileId};

/// Minimum combined literal count before literal share is meaningful.
const LITERAL_TABLE_MIN_LITERALS: usize = 8;

/// Behavioural difference that changes how content evidence is admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentContradiction {
    /// The endpoints carry no known contradiction.
    None,
    /// A behaviour-bearing operator changed.
    OperatorSubstitution,
    /// An unrelated external member-call selector changed.
    CallTargetSubstitution,
    /// An external selector gained or lost an async prefix or suffix; rename proof
    /// is invalid, but raw agreement may prove an edited copy.
    CallTargetAsyncEdit,
}

/// Raw-content evidence measured on exactly two endpoints.
#[derive(Debug, Clone, Copy)]
pub struct ContentEvidence {
    /// Fraction of authored collapsed positions whose raw bytes agree.
    pub agreement: f64,
    /// Whether both frontiers hold the same raw bytes at every position:
    /// a near-copy literal earns agreement but never exactness
    /// ([CLONE-BUCKETS-IDENTICAL]).
    pub exact: bool,
    /// Pair-specific Type-2 rename evidence.
    pub rename_consistency: f64,
    /// Whether the pair is a rename of the same code, whatever its
    /// literals do: every substituted identifier position is explained
    /// by one bijection, at least one substitution is corroborated, and
    /// the copy keeps at least as many names as it renames
    /// ([FUSED-CONTENT-GATE-RENAME]).
    pub consistent_rename: bool,
    /// Symmetric literal share across both endpoint frontiers.
    pub literal_fraction: f64,
    /// Whether authored content similarity was measured.
    pub measured: bool,
    /// Semantic contradiction found on these endpoints.
    pub contradiction: ContentContradiction,
}

impl ContentEvidence {
    /// Returns `max(agreement, rename_consistency)` for pair admission.
    #[must_use]
    pub fn support(self) -> f64 {
        crate::buckets::content_support(self.agreement, self.rename_consistency)
    }

    /// Whether the evidence admits the pair at `floor`
    /// ([FUSED-CONTENT-GATE]): it was measured, and either the pair is a
    /// contradiction-free rename ([FUSED-CONTENT-GATE-RENAME]) or its
    /// pooled support clears the floor. A changed operator still vetoes
    /// admission; an async call-selector edit must earn admission through
    /// measured content rather than automatic rename certification. One
    /// verdict is read by the pre-closure gate and rescue core alike.
    #[must_use]
    pub fn clears(self, floor: f64) -> bool {
        self.measured
            && self.clears_contradiction()
            && (self.consistent_rename || self.support() >= floor)
    }

    /// Whether no contradiction vetoes admission outright: a changed
    /// operator or call target does, an async call-selector edit does not.
    #[must_use]
    pub fn clears_contradiction(self) -> bool {
        matches!(
            self.contradiction,
            ContentContradiction::None | ContentContradiction::CallTargetAsyncEdit
        )
    }

    /// Returns explicit evidence for an unresolved pair.
    #[must_use]
    pub const fn unmeasured() -> Self {
        Self {
            agreement: 0.0,
            exact: false,
            rename_consistency: 0.0,
            consistent_rename: false,
            literal_fraction: 0.0,
            measured: false,
            contradiction: ContentContradiction::None,
        }
    }
}

/// Measures both content axes with no memo: the reference the memoised
/// measurements are held to.
#[cfg(test)]
pub(crate) fn measure_pair_content_indexed<S: BuildHasher, L: BuildHasher>(
    left: &Fingerprint,
    right: &Fingerprint,
    tree_index: &dyn crate::ast::TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
    interior: bool,
) -> ContentEvidence {
    let scope = PairScope {
        same_file: left.file_id == right.file_id,
        interior,
        core: false,
    };
    let left = member_content(left, tree_index, sources, languages);
    let right = member_content(right, tree_index, sources, languages);
    pair_evidence(left.as_ref().zip(right.as_ref()), sources, scope)
}

/// [FUSED-SHARED-SUBTREE-CORE] Measures both content axes over the code
/// two endpoints share: `core` is their Merkle-equal subtrees paired in
/// order ([`crate::overlap::OverlapMeasurer::aligned_core`]), so the
/// joined frontiers align position for position and every measure the
/// gate applies to a shape-equal pair applies here unchanged. An empty
/// or unresolvable core is unmeasured, and an unmeasured pair is never
/// admitted.
///
/// A changed operator is read over the whole endpoints first: the core
/// holds only what the two share, and a changed computation is exactly
/// what they do not ([FUSED-CONTENT-GATE]). A changed call target needs
/// positions to be told from a renamed collaborator's method, so on
/// endpoints that do not line up it is read over the core
/// ([FUSED-CONTENT-GATE-CALL-TARGET]).
#[cfg(test)]
pub(crate) fn measure_aligned_core<S: BuildHasher, L: BuildHasher>(
    endpoints: (&Fingerprint, &Fingerprint),
    core: &[(Fingerprint, Fingerprint)],
    tree_index: &dyn crate::ast::TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
    scope: PairScope,
) -> ContentEvidence {
    let Some(whole) = whole_contents(endpoints, tree_index, sources, languages) else {
        return ContentEvidence::unmeasured();
    };
    measure_core_contents(core, (&whole.0, &whole.1), sources, scope)
}

/// Reads one aligned core against already resolved whole endpoints.
fn measure_core_contents<S: BuildHasher>(
    core: &[(Fingerprint, Fingerprint)],
    whole: (&MemberContent, &MemberContent),
    sources: &HashMap<FileId, Vec<u8>, S>,
    scope: PairScope,
) -> ContentEvidence {
    if has_hard_contradiction(whole, sources) {
        return pair_evidence(Some(whole), sources, scope);
    }
    joined_core_evidence(core, whole, sources, scope)
}

/// Whether the whole pair changes an operator or an unrelated call target.
fn has_hard_contradiction<S: BuildHasher>(
    whole: (&MemberContent, &MemberContent),
    sources: &HashMap<FileId, Vec<u8>, S>,
) -> bool {
    matches!(
        pair_contradiction(whole.0, whole.1, sources),
        Some(
            ContentContradiction::OperatorSubstitution
                | ContentContradiction::CallTargetSubstitution
        )
    )
}

/// Measures a resolved core after whole-endpoint hard contradictions are ruled out.
fn joined_core_evidence<S: BuildHasher>(
    core: &[(Fingerprint, Fingerprint)],
    whole: (&MemberContent, &MemberContent),
    sources: &HashMap<FileId, Vec<u8>, S>,
    scope: PairScope,
) -> ContentEvidence {
    let joined = joined_content(core, whole);
    pair_evidence(
        joined.as_ref().map(|(left, right)| (left, right)),
        sources,
        scope,
    )
}

/// Both endpoints' whole frontiers, or `None` when either does not resolve.
#[cfg(test)]
fn whole_contents<S: BuildHasher, L: BuildHasher>(
    endpoints: (&Fingerprint, &Fingerprint),
    tree_index: &dyn crate::ast::TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
) -> Option<(MemberContent, MemberContent)> {
    member_content(endpoints.0, tree_index, sources, languages).zip(member_content(
        endpoints.1,
        tree_index,
        sources,
        languages,
    ))
}

/// Where the two endpoints sit, for the rename axis's scope rules
/// ([FUSED-CONTENT-GATE]).
#[derive(Clone, Copy)]
pub(crate) struct PairScope {
    /// Both endpoints are in one file, so the rename axis keeps its
    /// stricter same-file form.
    pub(crate) same_file: bool,
    /// Both endpoints are windows strictly inside an authored function,
    /// so a rename over a literal-free window cannot vouch for itself.
    pub(crate) interior: bool,
    /// The frontiers are the aligned core of a rescued pair
    /// ([FUSED-SHARED-SUBTREE-CORE]): the ordered-overlap and token
    /// floors the rescue demanded already vouch for the pair's
    /// vocabulary, so the rename test does not ask the core to keep as
    /// many names as it renames — a near-miss method that renames every
    /// local keeps nothing by that count.
    pub(crate) core: bool,
}

/// Builds the gate's evidence for two resolved content frontiers
/// ([FUSED-CONTENT-GATE-ORDER]): the axes are measured cheapest and most
/// decisive first, and the rename axes — the costly ones — only when a
/// hard contradiction has not already refused the pair and agreement
/// alone has not already cleared `floor`. The verdict `clears` reads is
/// identical to the full measurement's; a skipped rename axis is left
/// at its unmeasured value, and the literal share, which no gate reads,
/// is never measured here.
fn pair_gate_evidence<S: BuildHasher>(
    pair: Option<(&MemberContent, &MemberContent)>,
    sources: &HashMap<FileId, Vec<u8>, S>,
    scope: PairScope,
    floor: f64,
) -> ContentEvidence {
    let Some((left, right)) = pair else {
        return ContentEvidence::unmeasured();
    };
    let mut evidence = whole_pair_axes(left, right, sources);
    if evidence.clears(floor) || !evidence.clears_contradiction() {
        return evidence;
    }
    let (rename_consistency, consistent) = rename::rename_axes(left, right, sources, scope);
    evidence.rename_consistency = rename_consistency;
    evidence.consistent_rename = evidence.contradiction == ContentContradiction::None && consistent;
    evidence
}

/// Measures whole-pair content for [`crate::buckets::ClusterKind`]
/// classification, skipping [`rename::rename_axes`] and literal-share
/// measurement whenever whole-pair agreement and contradiction already fix the
/// exact classification ([CLONE-KIND-FOLD], [FUSED-CONTENT-GATE-ORDER]).
fn pair_kind_evidence<S: BuildHasher>(
    pair: Option<(&MemberContent, &MemberContent)>,
    sources: &HashMap<FileId, Vec<u8>, S>,
    scope: PairScope,
    decisive_agreement_floor: Option<f64>,
    shape_only_max_content: f64,
    embedding_supports: bool,
) -> ContentEvidence {
    let Some((left, right)) = pair else {
        return ContentEvidence::unmeasured();
    };
    let whole = whole_pair_axes(left, right, sources);
    let agreed = decisive_agreement_floor.is_some_and(|floor| {
        whole.clears_contradiction()
            && whole.agreement >= floor
            && whole.agreement > shape_only_max_content
    });
    let hard_rejected = !embedding_supports
        && !whole.clears_contradiction()
        && whole.agreement > shape_only_max_content;
    if agreed || hard_rejected {
        return whole;
    }
    let (rename_consistency, consistent) = rename::rename_axes(left, right, sources, scope);
    ContentEvidence {
        rename_consistency,
        consistent_rename: whole.contradiction == ContentContradiction::None && consistent,
        ..whole
    }
}

/// [CLONE-BUCKETS-STRUCTURAL-ONLY-COUNT-BOUND] (#566) Returns `false` when
/// every member of a same-hash, same-language subgroup resolves to aligned
/// frontiers of one length whose constant authored columns force every pair's
/// positional agreement strictly above `shape_only_max_content`.
///
/// Conservatively returns `true` when any member is unresolved, cross-language,
/// or has a different frontier length. Drops each frontier immediately so
/// memory stays `O(P)`.
pub(crate) fn same_hash_group_may_be_structural_only<S: BuildHasher, L: BuildHasher>(
    members: &[&Fingerprint],
    trees: &dyn crate::ast::TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
    shape_only_max_content: f64,
) -> bool {
    let Some((first, rest)) = members.split_first() else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    let Some(&shared_lang) = languages.get(&first.file_id) else {
        return true;
    };
    if rest
        .iter()
        .any(|member| languages.get(&member.file_id).copied() != Some(shared_lang))
    {
        return true;
    }
    let Some((first_keys, _)) = frontier::member_frontier_keys(first, trees, sources, languages)
    else {
        return true;
    };
    let mut const_keys: Vec<Option<frontier::LeafKey>> = first_keys.into_iter().map(Some).collect();
    for member in rest {
        let Some((keys, _)) = frontier::member_frontier_keys(member, trees, sources, languages)
        else {
            return true;
        };
        if keys.len() != const_keys.len() {
            return true;
        }
        for (slot, key) in const_keys.iter_mut().zip(keys) {
            if slot.is_some_and(|prev| prev != key) {
                *slot = None;
            }
        }
        let any_const_authored = const_keys
            .iter()
            .any(|slot| slot.is_some_and(|key| key.population.is_authored_content()));
        let any_varying = const_keys.iter().any(Option::is_none);
        if !any_const_authored && any_varying {
            return true;
        }
    }
    let const_authored = const_keys
        .iter()
        .filter(|slot| slot.is_some_and(|key| key.population.is_authored_content()))
        .count();
    let const_operator = const_keys
        .iter()
        .filter(|slot| slot.is_some_and(|key| !key.population.is_authored_content()))
        .count();
    let max_measured = const_keys.len().saturating_sub(const_operator);
    deslop_index::gate_math::agreement_ratio(const_authored, max_measured) <= shape_only_max_content
}

/// Builds pair evidence from two resolved content frontiers.
fn pair_evidence<S: BuildHasher>(
    pair: Option<(&MemberContent, &MemberContent)>,
    sources: &HashMap<FileId, Vec<u8>, S>,
    scope: PairScope,
) -> ContentEvidence {
    let Some((left, right)) = pair else {
        return ContentEvidence::unmeasured();
    };
    let whole = whole_pair_axes(left, right, sources);
    let (rename_consistency, consistent) = rename::rename_axes(left, right, sources, scope);
    ContentEvidence {
        rename_consistency,
        consistent_rename: whole.contradiction == ContentContradiction::None && consistent,
        literal_fraction: pair_literal_fraction(left, right),
        ..whole
    }
}

/// The whole-pair axes every measurement shares: agreement, exactness
/// and the hard contradiction. The rename axes and the literal share
/// stay unmeasured.
fn whole_pair_axes<S: BuildHasher>(
    left: &MemberContent,
    right: &MemberContent,
    sources: &HashMap<FileId, Vec<u8>, S>,
) -> ContentEvidence {
    ContentEvidence {
        agreement: pair_agreement(left, right, sources),
        exact: left.keys == right.keys,
        measured: true,
        contradiction: pair_contradiction(left, right, sources)
            .unwrap_or(ContentContradiction::None),
        ..ContentEvidence::unmeasured()
    }
}

/// Returns symmetric literal share across both endpoint frontiers.
fn pair_literal_fraction(left: &MemberContent, right: &MemberContent) -> f64 {
    let literals = left
        .keys
        .iter()
        .chain(&right.keys)
        .filter(|leaf| leaf.population == Population::Literal)
        .count();
    let vocabulary = left
        .keys
        .iter()
        .chain(&right.keys)
        .filter(|leaf| leaf.population != Population::Operator)
        .count();
    if literals < LITERAL_TABLE_MIN_LITERALS || vocabulary == 0 {
        return 0.0;
    }
    member_count(literals) / member_count(vocabulary)
}

/// Fraction of aligned authored positions whose raw bytes match, two
/// differing literal texts read by [`literal_bound::literal_text`].
fn pair_agreement<S: BuildHasher>(
    left: &MemberContent,
    right: &MemberContent,
    sources: &HashMap<FileId, Vec<u8>, S>,
) -> f64 {
    if left.keys.is_empty() && right.keys.is_empty() {
        return 1.0;
    }
    if !frontiers_aligned(left, right) {
        return key_set_jaccard(&left.keys, &right.keys);
    }
    positional_agreement(&left.keys, &right.keys, |index| {
        frontier::leaf_bytes(left, index, sources)
            .zip(frontier::leaf_bytes(right, index, sources))
            .map_or(LiteralText::Different, |(left, right)| {
                literal_bound::literal_text(left, right)
            })
    })
}

/// Semantic contradictions share one verdict across pair admission and explicit comparison.
fn pair_contradiction<S: BuildHasher>(
    left: &MemberContent,
    right: &MemberContent,
    sources: &HashMap<FileId, Vec<u8>, S>,
) -> Option<ContentContradiction> {
    if operator_contradiction(left, right) {
        Some(ContentContradiction::OperatorSubstitution)
    } else {
        call_targets::changed(left, right, sources).map(|change| match change {
            call_targets::CallTargetChange::AsyncEdit => ContentContradiction::CallTargetAsyncEdit,
            call_targets::CallTargetChange::Other => ContentContradiction::CallTargetSubstitution,
        })
    }
}

/// Returns a share, treating an empty evidence population as consistent.
fn vacuous_share(numerator: usize, denominator: usize) -> f64 {
    deslop_index::gate_math::agreement_ratio(numerator, denominator)
}

//! Rescue-eligibility, token-carried, and size-coherence predicates
//! ([FUSED-SHARED-SUBTREE], [PAIR-SIZE-COHERENCE]).

use super::{
    CandidatePair, PairScore, EMBEDDING_SUPPORT_FLOOR, LSH_ONLY_MIN_JACCARD,
    MAX_ENDPOINT_NODE_RATIO, SHARED_SUBTREE_MAX_UNSHARED_DENOMINATOR, SHARED_SUBTREE_MIN_JACCARD,
    SHARED_SUBTREE_MIN_NODE_COUNT, SHARED_SUBTREE_MIN_OVERLAP,
};
use crate::fingerprint::Fingerprint;

/// True for a pair worth measuring: dropped below its fused floor, or
/// below its LSH-only Jaccard floor, on a zero structural anchor, yet
/// carrying the token corroboration and endpoint substance the rescue
/// route requires ([FUSED-SHARED-SUBTREE]). Shared with the rescue pass
/// so the construction gate and the measurer can never disagree about
/// which pairs are rescue candidates.
pub(crate) fn rescue_eligible(pair: &CandidatePair) -> bool {
    let score = pair.score.finite();
    score.structural <= 0.0
        && (score.bounded_fused() < pair.fused_min_score || below_lsh_only_floor(pair))
        && score.token_jaccard >= SHARED_SUBTREE_MIN_JACCARD
        && pair.endpoint_node_counts.0 >= SHARED_SUBTREE_MIN_NODE_COUNT
        && shared_subtree_can_reach_floor(pair.endpoint_node_counts)
}

/// True for a token-only pair that clears the fused floor but not the
/// stricter LSH-only Jaccard floor. Construction refuses it, so without
/// the rescue it would be dropped unmeasured while a weaker pair below
/// the fused floor is measured.
fn below_lsh_only_floor(pair: &CandidatePair) -> bool {
    let score = pair.score.finite();
    score.structural <= 0.0
        && score.embedding_cos <= 0.0
        && score.token_jaccard < pair.lsh_only_min_jaccard
}

/// True for a pair the token axis carries on its own: no structural
/// anchor, no embedding support, Jaccard at the LSH-only floor, and the
/// fused floor cleared on that echo alone. [FUSED-CONTENT-GATE] holds such
/// a pair to the promote floor only when it is *unanchored* — when its
/// shared-subtree alignment has been measured and failed
/// [`SHARED_SUBTREE_MIN_OVERLAP`].
pub(crate) fn token_carried(pair: &CandidatePair) -> bool {
    let score = pair.score.finite();
    score.structural <= 0.0
        && score.embedding_cos < EMBEDDING_SUPPORT_FLOOR
        && score.token_jaccard >= LSH_ONLY_MIN_JACCARD
        && score.bounded_fused() >= pair.fused_min_score
        && pair.endpoint_node_counts.0 >= SHARED_SUBTREE_MIN_NODE_COUNT
        && shared_subtree_can_reach_floor(pair.endpoint_node_counts)
}

/// True for a pair whose shared-subtree alignment the rescue pass
/// measures: a rescue candidate ([`rescue_eligible`]), or a token-carried
/// pair whose content floor turns on that measurement
/// ([`token_carried`]).
pub(crate) fn alignment_required(pair: &CandidatePair) -> bool {
    rescue_eligible(pair) || token_carried(pair)
}

/// Whether endpoint sizes leave enough nodes for the smaller tree to
/// cover [`SHARED_SUBTREE_MIN_OVERLAP`] of the larger tree. The
/// complement form avoids overflow for corpus-sized node counts.
fn shared_subtree_can_reach_floor((smaller, larger): (usize, usize)) -> bool {
    let maximum_unshared = larger / SHARED_SUBTREE_MAX_UNSHARED_DENOMINATOR;
    smaller >= larger.saturating_sub(maximum_unshared)
}

/// True when the pair's endpoints live in different files
/// ([FUSED-SHARED-SUBTREE-SAME-FILE]).
pub(crate) fn crosses_files(left: &Fingerprint, right: &Fingerprint) -> bool {
    left.file_id != right.file_id
}

/// [FUSED-SHARED-SUBTREE] admission: a pair below the fused threshold
/// still enters clustering when its measured shared-subtree overlap
/// clears [`SHARED_SUBTREE_MIN_OVERLAP`], the independent token axis
/// corroborates at [`SHARED_SUBTREE_MIN_JACCARD`], and both endpoints
/// are substantive ([`SHARED_SUBTREE_MIN_NODE_COUNT`]).
pub(super) fn shared_subtree_rescued(pair: &CandidatePair, score: PairScore) -> bool {
    pair.shared_subtree_overlap >= SHARED_SUBTREE_MIN_OVERLAP
        && score.token_jaccard >= SHARED_SUBTREE_MIN_JACCARD
        && pair.endpoint_node_counts.0 >= SHARED_SUBTREE_MIN_NODE_COUNT
}

/// True when two endpoints are close enough in size to describe the same
/// code ([PAIR-SIZE-COHERENCE]). See [`MAX_ENDPOINT_NODE_RATIO`].
pub(super) fn endpoints_are_size_coherent((smaller, larger): (usize, usize)) -> bool {
    larger <= smaller.saturating_mul(MAX_ENDPOINT_NODE_RATIO)
}

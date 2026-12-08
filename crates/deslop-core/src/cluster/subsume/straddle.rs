//! [PIPELINE-CLUSTER-SUBSUME-STRADDLE] Straddling-window detection and removal.

use super::{all_occurrences_overlap, kernel::Region, log_subsumption, strictly_encloses, Cluster};
use crate::cluster::copied_runs::copied_union;

/// Which straddling window lacks independently copied overhang content.
#[derive(Clone, Copy)]
pub(super) enum Straddle {
    /// Only the first window lacks copied-overhang evidence.
    First,
    /// Only the second window lacks copied-overhang evidence.
    Second,
    /// Neither window has copied-overhang evidence.
    Both,
}

impl Straddle {
    /// Converts the two copied-overhang verdicts into removals.
    fn from_support(first: bool, second: bool) -> Option<Self> {
        match (first, second) {
            (true, true) => None,
            (true, false) => Some(Self::Second),
            (false, true) => Some(Self::First),
            (false, false) => Some(Self::Both),
        }
    }

    /// Returns the positions that must leave the published set.
    fn removed(self, first: usize, second: usize) -> [Option<usize>; 2] {
        match self {
            Self::First => [Some(first), None],
            Self::Second => [Some(second), None],
            Self::Both => [Some(first), Some(second)],
        }
    }

    /// Names the trace decision for the removal.
    fn decision(self) -> &'static str {
        match self {
            Self::Both => "drop_both_straddle",
            Self::First | Self::Second => "drop_unsupported_straddle",
        }
    }
}

/// Every pair of published views that straddles a third view, in rank order,
/// using the anchor-file sweep when available so disjoint published views never
/// pay `O(n^2)` straddle checks (#700/#616).
pub(super) fn straddling_pairs(
    region: &Region<'_>,
    published: &[usize],
) -> Vec<(usize, usize, Straddle)> {
    let Some(spans) = region.anchor_spans() else {
        return straddling_pairs_all(region, published);
    };
    let mut ordered: Vec<(usize, usize, usize)> = published
        .iter()
        .filter_map(|&view| spans.get(view).map(|&(start, end)| (start, end, view)))
        .collect();
    ordered.sort_unstable();
    let mut pairs = Vec::new();
    for (pos, &(_, left_end, left_view)) in ordered.iter().enumerate() {
        for &(right_start, _, right_view) in
            ordered.get(pos.saturating_add(1)..).unwrap_or_default()
        {
            if right_start > left_end {
                break;
            }
            let (first, second) = (left_view.min(right_view), left_view.max(right_view));
            if let Some(verdict) = detect_straddle(region, first, second) {
                pairs.push((first, second, verdict));
            }
        }
    }
    pairs.sort_unstable_by_key(|&(first, second, _)| (first, second));
    pairs
}

/// Fallback all-pairs straddle scan when views do not share a common anchor file.
fn straddling_pairs_all(region: &Region<'_>, published: &[usize]) -> Vec<(usize, usize, Straddle)> {
    let mut pairs = Vec::new();
    for (position, first) in published.iter().enumerate() {
        let later = published
            .get(position.saturating_add(1)..)
            .unwrap_or_default();
        for second in later {
            if let Some(verdict) = detect_straddle(region, *first, *second) {
                pairs.push((*first, *second, verdict));
            }
        }
    }
    pairs
}

/// Removes unsupported straddlers; a supported complete copy remains.
pub(super) fn remove_straddlers(
    region: &Region<'_>,
    straddled: &mut [bool],
    first: usize,
    second: usize,
    verdict: Straddle,
) {
    if let Some((left, right)) = region.pair(first, second) {
        let (survivor, discarded) = match verdict {
            Straddle::Second => (left, right),
            Straddle::First | Straddle::Both => (right, left),
        };
        log_subsumption(survivor, discarded, verdict.decision());
    }
    for index in verdict.removed(first, second).into_iter().flatten() {
        if let Some(slot) = straddled.get_mut(index) {
            *slot = true;
        }
    }
}

/// [PIPELINE-CLUSTER-SUBSUME-STRADDLE] Which overlapping window lacks
/// copied-overhang evidence when a third view lies inside both.
/// Same-file repeated members have no unambiguous geometric pairing.
fn detect_straddle(region: &Region<'_>, first: usize, second: usize) -> Option<Straddle> {
    let (left, right) = region.pair(first, second)?;
    if copied_union(&left.members, &right.members, region.sources()) {
        return None;
    }
    if !has_straddle_core(region, first, second, left, right) {
        return None;
    }
    Straddle::from_support(
        has_exclusive_copy(region, first, second, left, right),
        has_exclusive_copy(region, second, first, right, left),
    )
}

/// Geometric overlap plus an admitted copy strictly inside both windows.
fn has_straddle_core(
    region: &Region<'_>,
    first: usize,
    second: usize,
    left: &Cluster,
    right: &Cluster,
) -> bool {
    region.unambiguous(first)
        && region.unambiguous(second)
        && all_occurrences_overlap(&left.members, &right.members)
        && all_occurrences_overlap(&right.members, &left.members)
        && has_nested_core(region, first, second, left, right)
}

/// Whether a third view is nested in both candidate windows.
fn has_nested_core(
    region: &Region<'_>,
    first: usize,
    second: usize,
    left: &Cluster,
    right: &Cluster,
) -> bool {
    region.views().iter().enumerate().any(|(index, core)| {
        index != first
            && index != second
            && region.unambiguous(index)
            && strictly_encloses(&left.members, &core.members)
            && strictly_encloses(&right.members, &core.members)
    })
}

/// Whether a clone proves copied content outside the rival window.
fn has_exclusive_copy(
    region: &Region<'_>,
    outer_index: usize,
    rival_index: usize,
    outer: &Cluster,
    rival: &Cluster,
) -> bool {
    region.views().iter().enumerate().any(|(index, witness)| {
        index != outer_index
            && index != rival_index
            && region.unambiguous(index)
            && exclusive_clone(outer, rival, witness)
    })
}

/// A real clone covers only bytes the rival window does not include.
fn exclusive_clone(outer: &Cluster, rival: &Cluster, witness: &Cluster) -> bool {
    witness.kind.is_clone()
        && strictly_encloses(&outer.members, &witness.members)
        && witness
            .members
            .iter()
            .all(|member| rival.members.iter().all(|other| !member.overlaps(other)))
}

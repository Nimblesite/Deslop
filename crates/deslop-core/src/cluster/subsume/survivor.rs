//! Deterministic survivor selection for [PIPELINE-CLUSTER-SUBSUME].

use std::cmp::Ordering;

use super::{
    super::Cluster, covers_every_file, occurrences_describe_one_location, strictly_encloses,
    Nesting,
};
use crate::fingerprint::Fingerprint;

/// Which physical cluster view survives a subsumption comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Preference {
    /// The first view survives.
    First,
    /// The second view survives.
    Second,
    /// Neither view covers the other's files, so both survive.
    Neither,
}

impl Preference {
    /// The same verdict seen from the other view's side.
    fn flipped(self) -> Self {
        match self {
            Self::First => Self::Second,
            Self::Second => Self::First,
            Self::Neither => Self::Neither,
        }
    }
}

/// Pre-sorted members and distinct-file flag built once per view in a region
/// so pairwise checks allocate neither member vectors nor file sets.
pub(super) struct PreparedView<'a> {
    /// Underlying ranked cluster.
    pub(super) cluster: &'a Cluster,
    /// Members sorted by `(file_id, byte_range.start, byte_range.end)`.
    pub(super) sorted: Vec<&'a Fingerprint>,
    /// True when every member sits in a distinct file.
    pub(super) unique_files: bool,
}

impl<'a> PreparedView<'a> {
    /// Sorts `cluster.members` once and records whether every file is unique.
    pub(super) fn new(cluster: &'a Cluster) -> Self {
        let mut sorted: Vec<&'a Fingerprint> = cluster.members.iter().collect();
        sorted.sort_unstable_by_key(|member| {
            (
                member.file_id,
                member.byte_range.start,
                member.byte_range.end,
            )
        });
        let unique_files = sorted
            .windows(2)
            .all(|pair| pair.first().map(|m| m.file_id) != pair.get(1).map(|m| m.file_id));
        Self {
            cluster,
            sorted,
            unique_files,
        }
    }

    /// Bounding `[min_start, max_end]` across this view's occurrences in `file`,
    /// or `None` when the view has no occurrence in `file`.
    pub(super) fn file_span(&self, file: crate::state::FileId) -> Option<(usize, usize)> {
        let start_idx = self.sorted.partition_point(|member| member.file_id < file);
        let slice = self.sorted.get(start_idx..)?;
        let mut min_start = usize::MAX;
        let mut max_end = 0_usize;
        let mut found = false;
        for member in slice {
            if member.file_id != file {
                break;
            }
            min_start = min_start.min(member.byte_range.start);
            max_end = max_end.max(member.byte_range.end);
            found = true;
        }
        found.then_some((min_start, max_end))
    }
}

/// [PIPELINE-CLUSTER-SUBSUME] Zero-allocation twin of [`covers_same_region`]
/// reading pre-sorted views.
fn covers_same_region_prepared(first: &PreparedView<'_>, second: &PreparedView<'_>) -> bool {
    pair_one_to_one_sorted(&first.sorted, &second.sorted)
        || holds_evenly_prepared(first, second)
        || holds_evenly_prepared(second, first)
        || holds_shape_only(first.cluster, second.cluster)
        || holds_shape_only(second.cluster, first.cluster)
}

/// [PIPELINE-CLUSTER-SUBSUME] Two views are one duplication when their
/// copies pair one to one, or when one reads the other at a coarser grain.
#[cfg(test)]
pub(super) fn covers_same_region(first: &Cluster, second: &Cluster) -> bool {
    pair_one_to_one(&first.members, &second.members)
        || holds_evenly(&first.members, &second.members)
        || holds_evenly(&second.members, &first.members)
        || holds_shape_only(first, second)
        || holds_shape_only(second, first)
}

/// A shape-only view reports no duplication, so a wider view that holds
/// all of it, with some of it in each of its own copies, re-describes it
/// however unevenly ([CLONE-BUCKETS-STRUCTURAL-ONLY]).
pub(crate) fn holds_shape_only(outer: &Cluster, inner: &Cluster) -> bool {
    !inner.kind.is_clone()
        && strictly_encloses(&outer.members, &inner.members)
        && outer
            .members
            .iter()
            .all(|copy| inner.members.iter().any(|member| copy.covers(member)))
}

/// One distinct copy pairs with one distinct copy by containment over
/// already-sorted member slices.
fn pair_one_to_one_sorted(left: &[&Fingerprint], right: &[&Fingerprint]) -> bool {
    !left.is_empty()
        && left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(mine, theirs)| occurrences_describe_one_location(mine, theirs))
}

/// One distinct copy pairs with one distinct copy by containment.
/// Election has already removed overlapping members within each file, so
/// containment pairs preserve file-and-start order.
#[cfg(test)]
fn pair_one_to_one(first: &[Fingerprint], second: &[Fingerprint]) -> bool {
    if first.is_empty() || first.len() != second.len() {
        return false;
    }
    let mut left: Vec<_> = first.iter().collect();
    let mut right: Vec<_> = second.iter().collect();
    left.sort_unstable_by_key(|member| (member.file_id, member.byte_range.start));
    right.sort_unstable_by_key(|member| (member.file_id, member.byte_range.start));
    pair_one_to_one_sorted(&left, &right)
}

/// Every `outer` copy holds the same number of `inner` copies, using
/// `outer.unique_files` directly without building a `BTreeSet`.
fn holds_evenly_prepared(outer: &PreparedView<'_>, inner: &PreparedView<'_>) -> bool {
    if !outer.unique_files {
        return false;
    }
    holds_evenly_checked(&outer.cluster.members, &inner.cluster.members)
}

/// Every `outer` copy holds the same number of `inner` copies, and each
/// `inner` copy lies in exactly one `outer` copy. A window that holds two
/// copies where another holds one cannot stand in for them.
#[cfg(test)]
fn holds_evenly(outer: &[Fingerprint], inner: &[Fingerprint]) -> bool {
    if !copies_in_distinct_files(outer) {
        return false;
    }
    holds_evenly_checked(outer, inner)
}

/// Shared inner check for [`holds_evenly`] once `outer`'s distinct-file rule holds.
fn holds_evenly_checked(outer: &[Fingerprint], inner: &[Fingerprint]) -> bool {
    let mut counts = outer.iter().map(|copy| held_by(copy, inner));
    counts.next().is_some_and(|first| {
        first > 0
            && counts.all(|count| count == first)
            && inner.iter().all(|member| holders_of(member, outer) == 1)
    })
}

/// Whether every copy lies in a file of its own. Two wider copies in one
/// file are two places in it, and the copies each holds repeat inside that
/// file beside the pair: the blocks repeated inside each of two vite HMR
/// tests are judged CLEARLY IN beside the test pair (corpus register).
#[cfg(test)]
fn copies_in_distinct_files(copies: &[Fingerprint]) -> bool {
    let files: std::collections::BTreeSet<_> = copies.iter().map(|copy| copy.file_id).collect();
    files.len() == copies.len()
}

/// How many of `members` lie inside `copy`.
fn held_by(copy: &Fingerprint, members: &[Fingerprint]) -> usize {
    members.iter().filter(|member| copy.covers(member)).count()
}

/// How many of `copies` hold `member`.
fn holders_of(member: &Fingerprint, copies: &[Fingerprint]) -> usize {
    copies.iter().filter(|copy| copy.covers(member)).count()
}

/// Zero-allocation twin of [`same_region_survivor`] for pre-sorted region views.
pub(super) fn same_region_survivor_prepared(
    first: &PreparedView<'_>,
    second: &PreparedView<'_>,
) -> Preference {
    if !covers_same_region_prepared(first, second) {
        return Preference::Neither;
    }
    survivor_after_region_match(first.cluster, second.cluster)
}

/// Which of two views survives when they describe the same duplication,
/// or [`Preference::Neither`] when they do not. Enclosure is nominated
/// in both directions: neither argument is a nesting role, so either may
/// be the physical encloser.
#[cfg(test)]
pub(super) fn same_region_survivor(first: &Cluster, second: &Cluster) -> Preference {
    if !covers_same_region(first, second) {
        return Preference::Neither;
    }
    survivor_after_region_match(first, second)
}

/// Picks the preferred view once `first` and `second` are proven to cover the same region.
fn survivor_after_region_match(first: &Cluster, second: &Cluster) -> Preference {
    if strictly_encloses(&second.members, &first.members) {
        return preferred_view(second, first, Nesting::ProposedEncloses).flipped();
    }
    let nesting = if strictly_encloses(&first.members, &second.members) {
        Nesting::ProposedEncloses
    } else {
        Nesting::Neither
    };
    preferred_view(first, second, nesting)
}

/// Applies the exact survivor order from [PIPELINE-CLUSTER-SUBSUME].
pub(super) fn preferred_view(first: &Cluster, second: &Cluster, nesting: Nesting) -> Preference {
    match file_coverage(first, second) {
        Some(preference) => preference,
        None if nesting == Nesting::ProposedEncloses => Preference::First,
        None => compare_coverage_mass_and_id(first, second),
    }
}

/// Preserves every file before considering geometry or mass.
fn file_coverage(first: &Cluster, second: &Cluster) -> Option<Preference> {
    match (
        covers_every_file(&first.members, &second.members),
        covers_every_file(&second.members, &first.members),
    ) {
        (false, false) => Some(Preference::Neither),
        (false, true) => Some(Preference::Second),
        (true, false) => Some(Preference::First),
        (true, true) => None,
    }
}

/// Uses occurrence coverage, duplicated mass, then stable id.
fn compare_coverage_mass_and_id(first: &Cluster, second: &Cluster) -> Preference {
    match outranks(first, second) {
        Ordering::Less => Preference::Second,
        Ordering::Equal | Ordering::Greater => Preference::First,
    }
}

/// The survivor order's final tie-break — occurrence coverage, duplicated
/// mass, then stable id — as a total order: `Greater` when `first` leads.
/// Total, so it can decide a cycle ([PIPELINE-CLUSTER-SUBSUME-CYCLE]).
pub(super) fn outranks(first: &Cluster, second: &Cluster) -> Ordering {
    first
        .members
        .len()
        .cmp(&second.members.len())
        .then_with(|| first.mass.cmp(&second.mass))
        .then_with(|| second.id.cmp(&first.id))
}

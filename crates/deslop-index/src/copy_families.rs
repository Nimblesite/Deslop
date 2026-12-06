//! Exact per-row rarest-first prefix index for edited-copy data-row families
//! and copied-pair checks ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT]).
//!
//! Two sets count as edited copies ([`mostly_shared_sorted`]) when the smaller
//! has at least [`MIN_COPY_STRINGS`] (`4`) elements and at least three quarters
//! of the smaller set appear in the larger (`shared * 4 >= smaller * 3`). Each
//! set of size `n >= 4` needs `k(n) = ceil(3 * n / 4)` matches when it is the
//! smaller side, so its rarest `n - k(n) + 1` elements must hit any matching
//! larger or equal partner (`proofs/RecoveryIndex.lean` `pigeonhole_prefix`).

use std::{cmp::Ordering, collections::BTreeSet, hash::Hash};

use crate::fnv::{sort_small_or_std, SmallMap, SmallSet};

mod builder;
#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod tests;

/// Fewest rows that form a split edited-copy family.
pub const MIN_FAMILY_ROWS: usize = 2;
/// Fewest strings a member must hold before sharing them shows a copy.
pub const MIN_COPY_STRINGS: usize = 4;
/// Numerator of the minimum shared fraction of the smaller set (`3/4`).
pub const COPY_SHARE_NUMERATOR: usize = 3;
/// Denominator of the minimum shared fraction of the smaller set (`3/4`).
pub const COPY_SHARE_DENOMINATOR: usize = 4;
/// Minimum intersection size implied by `smaller >= 4` and `shared * 4 >= smaller * 3`.
pub const MIN_SHARED_STRINGS: usize = 3;

/// Result of [`edited_copy_families_indexed`], carrying the deterministic
/// comparison count for observability and scaling tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyFamiliesOutcome {
    /// Families of size `>= MIN_FAMILY_ROWS` in exact pairwise merge order.
    pub families: Vec<Vec<usize>>,
    /// Number of [`mostly_shared_sorted`] set comparisons executed.
    pub comparisons: usize,
}

/// Result of [`some_pair_copied_indexed`] / [`sets_are_copies_indexed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairCopyOutcome {
    /// Boolean verdict.
    pub matched: bool,
    /// Number of [`mostly_shared_sorted`] set comparisons executed.
    pub comparisons: usize,
}

/// A row proven to hold at least [`MIN_COPY_STRINGS`] sorted strings, making
/// prefix extraction infallible ([REVIEW-PREFIX-SILENT-SKIP]).
#[derive(Clone, Copy)]
pub(super) struct Eligible<'a, T> {
    /// Every string in the row, strictly sorted.
    pub(super) all: &'a [T],
}

/// Returns `Some` only for rows that can participate in edited-copy matching;
/// this is the sole place an ineligible row is skipped.
pub(super) fn eligible<T>(set: &[T]) -> Option<Eligible<'_, T>> {
    (set.len() >= MIN_COPY_STRINGS).then_some(Eligible { all: set })
}

/// Minimum shared elements required when `set_len` is the smaller set.
#[must_use]
pub const fn min_shared_for_size(set_len: usize) -> usize {
    if set_len < MIN_COPY_STRINGS {
        0
    } else {
        set_len
            .saturating_mul(COPY_SHARE_NUMERATOR)
            .div_ceil(COPY_SHARE_DENOMINATOR)
    }
}

/// Number of rarest elements indexed for a set of length `set_len`.
#[must_use]
pub const fn prefix_len_for_copy_share(set_len: usize) -> usize {
    if set_len < MIN_COPY_STRINGS {
        0
    } else {
        set_len
            .saturating_sub(min_shared_for_size(set_len))
            .saturating_add(1)
    }
}

/// True when two strictly-sorted deduplicated slices share at least `3/4` of
/// the smaller slice and the smaller slice has at least [`MIN_COPY_STRINGS`]
/// elements.
#[must_use]
pub fn mostly_shared_sorted<T: Ord>(left: &[T], right: &[T]) -> bool {
    let smaller = left.len().min(right.len());
    if smaller < MIN_COPY_STRINGS {
        return false;
    }
    let shared = sorted_intersection_count(left, right);
    shared.saturating_mul(COPY_SHARE_DENOMINATOR) >= smaller.saturating_mul(COPY_SHARE_NUMERATOR)
}

/// Two-pointer intersection cardinality over strictly-sorted slices.
fn sorted_intersection_count<T: Ord>(left: &[T], right: &[T]) -> usize {
    let (mut left_idx, mut right_idx, mut shared) = (0_usize, 0_usize, 0_usize);
    while let (Some(left_item), Some(right_item)) = (left.get(left_idx), right.get(right_idx)) {
        match left_item.cmp(right_item) {
            Ordering::Less => left_idx = left_idx.saturating_add(1),
            Ordering::Greater => right_idx = right_idx.saturating_add(1),
            Ordering::Equal => {
                shared = shared.saturating_add(1);
                left_idx = left_idx.saturating_add(1);
                right_idx = right_idx.saturating_add(1);
            }
        }
    }
    shared
}

/// True when every pair of sets satisfies [`mostly_shared_sorted`].
#[must_use]
pub fn sets_are_copies_indexed<T: Ord + Hash>(sets: &[BTreeSet<T>]) -> PairCopyOutcome {
    let slices = btrees_to_sorted(sets);
    let refs: Vec<&[&T]> = slices.iter().map(Vec::as_slice).collect();
    sets_are_copies_sorted(&refs)
}

/// Sorted-slice production core for [`sets_are_copies_indexed`].
#[must_use]
pub fn sets_are_copies_sorted<T: Ord + Hash + Copy>(sets: &[&[T]]) -> PairCopyOutcome {
    if sets.len() < MIN_FAMILY_ROWS {
        return PairCopyOutcome {
            matched: true,
            comparisons: 0,
        };
    }
    if sets.iter().any(|set| set.len() < MIN_COPY_STRINGS) {
        return PairCopyOutcome {
            matched: false,
            comparisons: 0,
        };
    }
    let unique = deduplicate_slices(sets);
    if unique.len() < MIN_FAMILY_ROWS || common_core_certifies_all(&unique) {
        return PairCopyOutcome {
            matched: true,
            comparisons: 0,
        };
    }
    if smallest_prefix_cannot_cover_all(&unique) {
        return PairCopyOutcome {
            matched: false,
            comparisons: 0,
        };
    }
    check_all_pairs(&unique)
}

/// True when some pair of sets satisfies [`mostly_shared_sorted`].
#[must_use]
pub fn some_pair_copied_indexed<T: Ord + Hash>(sets: &[BTreeSet<T>]) -> PairCopyOutcome {
    let slices = btrees_to_sorted(sets);
    let refs: Vec<&[&T]> = slices.iter().map(Vec::as_slice).collect();
    some_pair_copied_sorted(&refs, None::<&dyn Fn(usize) -> usize>)
}

/// True when some pair of sets in different groups (`group_of(i) != group_of(j)`)
/// satisfies [`mostly_shared_sorted`], without cloning any input set.
#[must_use]
pub fn some_pair_copied_across_groups<T: Ord + Hash, G: Eq>(
    sets: &[&BTreeSet<T>],
    group_of: impl Fn(usize) -> G,
) -> PairCopyOutcome {
    let slices: Vec<Vec<&T>> = sets
        .iter()
        .map(|set| set.iter().collect::<Vec<&T>>())
        .collect();
    let refs: Vec<&[&T]> = slices.iter().map(Vec::as_slice).collect();
    some_pair_copied_sorted(&refs, Some(&group_of))
}

/// Groups member indices into edited-copy families in exact pairwise order
/// ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT]).
#[must_use]
pub fn edited_copy_families_indexed<T: Ord + Hash>(sets: &[BTreeSet<T>]) -> CopyFamiliesOutcome {
    let slices = btrees_to_sorted(sets);
    let refs: Vec<&[&T]> = slices.iter().map(Vec::as_slice).collect();
    edited_copy_families_sorted(&refs)
}

/// Sorted-slice production core for [`edited_copy_families_indexed`].
#[must_use]
pub fn edited_copy_families_sorted<T: Ord + Hash + Copy>(sets: &[&[T]]) -> CopyFamiliesOutcome {
    let frequencies = eligible_frequencies(sets);
    if frequencies.is_empty() {
        return CopyFamiliesOutcome {
            families: Vec::new(),
            comparisons: 0,
        };
    }
    builder::build_families(sets, &frequencies)
}

/// Sorted-slice production core for `some_pair_copied*` using the same
/// two-table (`P` + `F`) per-row rarest prefix index.
#[must_use]
pub fn some_pair_copied_sorted<T: Ord + Hash + Copy, G: Eq>(
    sets: &[&[T]],
    group_of: Option<&dyn Fn(usize) -> G>,
) -> PairCopyOutcome {
    let frequencies = eligible_frequencies(sets);
    if frequencies.is_empty() {
        return PairCopyOutcome {
            matched: false,
            comparisons: 0,
        };
    }
    builder::find_any_copied_pair(sets, &frequencies, group_of)
}

/// Converts `BTreeSet`s into contiguous sorted element vectors.
fn btrees_to_sorted<T: Ord>(sets: &[BTreeSet<T>]) -> Vec<Vec<&T>> {
    sets.iter().map(|set| set.iter().collect()).collect()
}

/// Deduplicates slices while preserving first-seen order.
fn deduplicate_slices<'a, T: Ord + Hash>(sets: &[&'a [T]]) -> Vec<&'a [T]> {
    let mut seen: SmallSet<&'a [T]> = SmallSet::default();
    let mut unique = Vec::with_capacity(sets.len());
    for &set in sets {
        if seen.insert(set) {
            unique.push(set);
        }
    }
    unique
}

/// O(N) common-core certification for `sets_are_copies`: if the intersection of
/// every unique set already covers `>= 3/4` of the second-largest set, then
/// every distinct pair automatically satisfies [`mostly_shared_sorted`].
fn common_core_certifies_all<T: Ord + Copy>(unique: &[&[T]]) -> bool {
    let Some((&first, rest)) = unique.split_first() else {
        return true;
    };
    let mut core: Vec<T> = first.to_vec();
    let (mut largest, mut second) = (first.len(), 0_usize);
    for &set in rest {
        intersect_core_in_place(&mut core, set);
        if set.len() >= largest {
            second = largest;
            largest = set.len();
        } else if set.len() > second {
            second = set.len();
        }
    }
    core.len().saturating_mul(COPY_SHARE_DENOMINATOR) >= second.saturating_mul(COPY_SHARE_NUMERATOR)
}

/// Intersects sorted `core` with sorted `right` in place with zero allocation.
fn intersect_core_in_place<T: Ord + Copy>(core: &mut Vec<T>, right: &[T]) {
    let len = core.len();
    let (mut read_idx, mut right_idx, mut write_idx) = (0_usize, 0_usize, 0_usize);
    while read_idx < len {
        let Some(&left_item) = core.get(read_idx) else {
            break;
        };
        let Some(&right_item) = right.get(right_idx) else {
            break;
        };
        match left_item.cmp(&right_item) {
            Ordering::Less => read_idx = read_idx.saturating_add(1),
            Ordering::Greater => right_idx = right_idx.saturating_add(1),
            Ordering::Equal => {
                if let Some(dst) = core.get_mut(write_idx) {
                    *dst = left_item;
                }
                write_idx = write_idx.saturating_add(1);
                read_idx = read_idx.saturating_add(1);
                right_idx = right_idx.saturating_add(1);
            }
        }
    }
    core.truncate(write_idx);
}

/// O(N) pigeonhole rejection for `sets_are_copies`: let `smallest` be a shortest
/// unique set. Every other unique set must hit at least one element of
/// `smallest`'s rarest prefix (`pigeonhole_prefix`), so the sum of `(freq(e) - 1)`
/// across `smallest`'s rarest prefix must be at least `unique.len() - 1`. If not,
/// some set shares no element with `smallest`'s prefix and cannot be a copy.
fn smallest_prefix_cannot_cover_all<T: Ord + Hash + Copy>(unique: &[&[T]]) -> bool {
    let Some(smallest) = unique
        .iter()
        .copied()
        .min_by_key(|set| set.len())
        .and_then(eligible)
    else {
        return false;
    };
    let frequencies = eligible_frequencies(unique);
    let prefix = rarest_prefix(&smallest, &frequencies);
    let max_partners: usize = prefix
        .iter()
        .map(|elem| {
            frequencies
                .get(elem)
                .copied()
                .unwrap_or(0)
                .saturating_sub(1)
        })
        .fold(0_usize, usize::saturating_add);
    max_partners < unique.len().saturating_sub(1)
}

/// Checks every distinct pair in `unique`, short-circuiting on the first miss.
fn check_all_pairs<T: Ord>(unique: &[&[T]]) -> PairCopyOutcome {
    let mut comparisons = 0_usize;
    for (index, &left) in unique.iter().enumerate() {
        for &right in unique.iter().skip(index.saturating_add(1)) {
            comparisons = comparisons.saturating_add(1);
            if !mostly_shared_sorted(left, right) {
                return PairCopyOutcome {
                    matched: false,
                    comparisons,
                };
            }
        }
    }
    PairCopyOutcome {
        matched: true,
        comparisons,
    }
}

/// Counts element frequencies across eligible (`len >= MIN_COPY_STRINGS`) sets;
/// returns an empty map when fewer than two sets are eligible.
fn eligible_frequencies<T: Ord + Hash + Copy>(sets: &[&[T]]) -> SmallMap<T, usize> {
    let eligible = sets
        .iter()
        .filter(|set| set.len() >= MIN_COPY_STRINGS)
        .count();
    if eligible < MIN_FAMILY_ROWS {
        return SmallMap::default();
    }
    let mut frequencies: SmallMap<T, usize> = SmallMap::default();
    for &set in sets.iter().filter(|set| set.len() >= MIN_COPY_STRINGS) {
        for &elem in set {
            frequencies.update_or_default(elem, |slot| *slot = slot.saturating_add(1));
        }
    }
    frequencies
}

/// Returns the `prefix_len_for_copy_share(row.all.len())` rarest elements of
/// an eligible row under global ascending `(frequency, element)` order.
pub(super) fn rarest_prefix<T: Ord + Hash + Copy>(
    row: &Eligible<'_, T>,
    frequencies: &SmallMap<T, usize>,
) -> Vec<T> {
    let mut keyed: Vec<(usize, T)> = Vec::with_capacity(row.all.len());
    for &elem in row.all {
        let freq = frequencies.get(&elem).copied().unwrap_or(0);
        keyed.push((freq, elem));
    }
    sort_small_or_std(&mut keyed, |left, right| {
        left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1))
    });
    let keep = prefix_len_for_copy_share(row.all.len());
    let mut prefix = Vec::with_capacity(keep);
    for &(_, elem) in keyed.iter().take(keep) {
        prefix.push(elem);
    }
    prefix
}

#[cfg(any(test, kani))]
/// Materialises a sorted deduplicated slice in a stack buffer from a 6-bit
/// subset mask over `{0, 1, 2, 3, 4, 5}`.
pub(super) fn sorted_from_mask_6(mask: u8) -> ([u8; 6], usize) {
    let mut out = [0_u8; 6];
    let mut len = 0_usize;
    for bit in 0_u8..6 {
        if (mask & (1_u8 << bit)) != 0 {
            if let Some(slot) = out.get_mut(len) {
                *slot = bit;
                len = len.saturating_add(1);
            }
        }
    }
    (out, len)
}

#[cfg(any(test, kani))]
/// Reference pairwise implementation over sorted slices, used only for Kani
/// proofs and exhaustive equivalence tests.
fn edited_copy_families_pairwise_sorted<T: Ord>(sets: &[&[T]]) -> Vec<Vec<usize>> {
    let mut families: Vec<Vec<usize>> = Vec::new();
    for (position, &payload) in sets.iter().enumerate() {
        let (mut joined, rest): (Vec<_>, Vec<_>) = families.into_iter().partition(|family| {
            family
                .iter()
                .filter_map(|member| sets.get(*member))
                .any(|other| mostly_shared_sorted(payload, other))
        });
        let mut family: Vec<usize> = joined.drain(..).flatten().collect();
        family.push(position);
        families = rest;
        families.push(family);
    }
    families.retain(|family| family.len() >= MIN_FAMILY_ROWS);
    families
}

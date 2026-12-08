//! Kani bounded model-checking proofs for [`super`] on the real production
//! sorted-slice functions over a non-vacuous 6-element universe (`masks < 64`),
//! where pairs of eligible `>= 4`-sets include both copies (`shared >= 3`) and
//! non-copies (`shared == 2`).

use super::{
    edited_copy_families_pairwise_sorted, edited_copy_families_sorted, min_shared_for_size,
    mostly_shared_sorted, prefix_len_for_copy_share, sets_are_copies_sorted,
    some_pair_copied_sorted, sorted_from_mask_6 as sorted_from_mask, COPY_SHARE_DENOMINATOR,
    COPY_SHARE_NUMERATOR, MIN_COPY_STRINGS, MIN_SHARED_STRINGS,
};

/// [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] `mostly_shared_sorted` is symmetric,
/// refuses sets smaller than `MIN_COPY_STRINGS`, and implies `min_shared_for_size`.
#[kani::proof]
#[kani::unwind(7)]
fn mostly_shared_min_bound_and_symmetry() {
    let m1: u8 = kani::any();
    let m2: u8 = kani::any();
    kani::assume(m1 < 64 && m2 < 64);
    let (b1, l1) = sorted_from_mask(m1);
    let (b2, l2) = sorted_from_mask(m2);
    let left = b1.get(..l1).unwrap_or(&[]);
    let right = b2.get(..l2).unwrap_or(&[]);
    let forward = mostly_shared_sorted(left, right);
    let backward = mostly_shared_sorted(right, left);
    assert_eq!(forward, backward);
    if forward {
        let smaller = left.len().min(right.len());
        assert!(smaller >= MIN_COPY_STRINGS);
        let shared = super::sorted_intersection_count(left, right);
        assert!(shared >= MIN_SHARED_STRINGS);
        assert!(shared >= min_shared_for_size(smaller));
    }
}

/// [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] Per-row prefix length leaves strictly
/// fewer than `min_shared_for_size(len)` elements outside the prefix.
#[kani::proof]
fn prefix_len_for_copy_share_sound() {
    let len: usize = kani::any();
    kani::assume(len <= 64);
    let prefix = prefix_len_for_copy_share(len);
    let need = min_shared_for_size(len);
    if len < MIN_COPY_STRINGS {
        assert_eq!(prefix, 0);
        assert_eq!(need, 0);
    } else {
        assert!(
            need.saturating_mul(COPY_SHARE_DENOMINATOR) >= len.saturating_mul(COPY_SHARE_NUMERATOR)
        );
        assert!(prefix <= len);
        assert!(len.saturating_sub(prefix) < need);
    }
}

/// [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] `edited_copy_families_sorted` returns
/// the exact same families, family order, and member order as the pairwise
/// reference for every 3-member input over a 6-element universe (reaching
/// non-copy pairs, splits, and merges).
#[kani::proof]
#[kani::unwind(7)]
fn copy_families_index_is_exact() {
    let m0: u8 = kani::any();
    let m1: u8 = kani::any();
    let m2: u8 = kani::any();
    kani::assume(m0 < 64 && m1 < 64 && m2 < 64);

    let (b0, l0) = sorted_from_mask(m0);
    let (b1, l1) = sorted_from_mask(m1);
    let (b2, l2) = sorted_from_mask(m2);
    let input = [
        b0.get(..l0).unwrap_or(&[]),
        b1.get(..l1).unwrap_or(&[]),
        b2.get(..l2).unwrap_or(&[]),
    ];

    let indexed = edited_copy_families_sorted(&input);
    let pairwise = edited_copy_families_pairwise_sorted(&input);
    assert_eq!(indexed.families, pairwise);
}

/// [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] `sets_are_copies_sorted` matches the
/// all-pairs `mostly_shared_sorted` predicate identically over a 6-element
/// universe (including eligible non-copy pairs).
#[kani::proof]
#[kani::unwind(7)]
fn sets_are_copies_index_is_exact() {
    let m0: u8 = kani::any();
    let m1: u8 = kani::any();
    let m2: u8 = kani::any();
    kani::assume(m0 < 64 && m1 < 64 && m2 < 64);

    let (b0, l0) = sorted_from_mask(m0);
    let (b1, l1) = sorted_from_mask(m1);
    let (b2, l2) = sorted_from_mask(m2);
    let s0 = b0.get(..l0).unwrap_or(&[]);
    let s1 = b1.get(..l1).unwrap_or(&[]);
    let s2 = b2.get(..l2).unwrap_or(&[]);
    let input = [s0, s1, s2];

    let indexed = sets_are_copies_sorted(&input).matched;
    let pairwise = mostly_shared_sorted(s0, s1)
        && mostly_shared_sorted(s0, s2)
        && mostly_shared_sorted(s1, s2);
    assert_eq!(indexed, pairwise);
}

/// [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] `some_pair_copied_sorted` (both
/// unrestricted and cross-group) matches pairwise search identically over a
/// 6-element universe.
#[kani::proof]
#[kani::unwind(7)]
fn some_pair_copied_across_groups_is_exact() {
    let m0: u8 = kani::any();
    let m1: u8 = kani::any();
    let m2: u8 = kani::any();
    let g0: u8 = kani::any();
    let g1: u8 = kani::any();
    let g2: u8 = kani::any();
    kani::assume(m0 < 64 && m1 < 64 && m2 < 64);
    kani::assume(g0 < 3 && g1 < 3 && g2 < 3);

    let (b0, l0) = sorted_from_mask(m0);
    let (b1, l1) = sorted_from_mask(m1);
    let (b2, l2) = sorted_from_mask(m2);
    let s0 = b0.get(..l0).unwrap_or(&[]);
    let s1 = b1.get(..l1).unwrap_or(&[]);
    let s2 = b2.get(..l2).unwrap_or(&[]);
    let input = [s0, s1, s2];
    let groups = [g0, g1, g2];

    let unrestricted = some_pair_copied_sorted(&input, None::<&dyn Fn(usize) -> u8>).matched;
    let pairwise_any = mostly_shared_sorted(s0, s1)
        || mostly_shared_sorted(s0, s2)
        || mostly_shared_sorted(s1, s2);
    assert_eq!(unrestricted, pairwise_any);

    let group_fn = |idx: usize| groups.get(idx).copied().unwrap_or(0);
    let cross = some_pair_copied_sorted(&input, Some(&group_fn)).matched;
    let pairwise_cross = (g0 != g1 && mostly_shared_sorted(s0, s1))
        || (g0 != g2 && mostly_shared_sorted(s0, s2))
        || (g1 != g2 && mostly_shared_sorted(s1, s2));
    assert_eq!(cross, pairwise_cross);
}

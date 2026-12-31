//! Kani bounded model-checking proofs for [`super`] on the real production
//! sorted-slice functions over a non-vacuous 6-element universe (`masks < 64`),
//! where pairs of eligible `>= 4`-sets include both copies (`shared >= 3`) and
//! non-copies (`shared == 2`).

use super::{
    min_shared_for_size, mostly_shared_sorted, prefix_len_for_copy_share,
    sorted_from_mask_6 as sorted_from_mask, COPY_SHARE_DENOMINATOR, COPY_SHARE_NUMERATOR,
    MIN_COPY_STRINGS, MIN_SHARED_STRINGS,
};

/// One symbolic set over the 6-element universe.
fn any_set() -> ([u8; 6], usize) {
    let mask: u8 = kani::any();
    kani::assume(mask < 64);
    sorted_from_mask(mask)
}

/// [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] `mostly_shared_sorted` is symmetric,
/// refuses sets smaller than `MIN_COPY_STRINGS`, and implies `min_shared_for_size`.
#[kani::proof]
#[kani::unwind(7)]
fn mostly_shared_min_bound_and_symmetry() {
    let (b1, l1) = any_set();
    let (b2, l2) = any_set();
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

//! Formally verified pair-content gate mathematics shared by `deslop-core`
//! and [`crate::recovery_index`] ([FUSED-CONTENT-GATE],
//! [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
//!
//! Every ratio, floor bound, shingle overlap, symbol-boundary check,
//! sorted-pair lookup, and transformation-sibling affix strip lives here once
//! and is called directly from `deslop-core` so the recovery index and the
//! gate share one exact arithmetic definition with zero duplication.

use std::cmp::Ordering;

/// Half-saturation anchor mass for rename evidence (`anchors / (anchors + 4.0)`).
pub const RENAME_EVIDENCE_HALF_MASS: f64 = 4.0;
/// Exact agreement returned when zero positions are measured.
pub const VACUOUS_AGREEMENT: f64 = 1.0;
/// Bytes per shingle when two literals' texts are compared: one `u64`.
pub const SHINGLE_BYTES: usize = size_of::<u64>();
/// The byte that makes a literal an embedded document: it spans lines.
pub const NEWLINE: u8 = b'\n';
/// IEEE-754 double bit pattern for `2^52` (`4503599627370496.0`), whose ULP is
/// `1.0`, enabling exact cast-free `const fn` conversion of every `u32`.
const F64_TWO_POW_52_BITS: u64 = 0x4330_0000_0000_0000;

/// Lossless `const fn` widening from `u32` to `u64` without `as` casts.
const fn widen_u32(value: u32) -> u64 {
    let [b0, b1, b2, b3] = value.to_le_bytes();
    u64::from_le_bytes([b0, b1, b2, b3, 0, 0, 0, 0])
}

/// Lossless `const fn` conversion of any `u32` to `f64` (bit-identical to
/// `f64::from(value)` for all `0..=u32::MAX`).
#[must_use]
pub const fn u32_to_f64(value: u32) -> f64 {
    f64::from_bits(F64_TWO_POW_52_BITS | widen_u32(value)) - f64::from_bits(F64_TWO_POW_52_BITS)
}

/// Lossless small-count conversion for agreement, Jaccard, and anchor ratios.
#[must_use]
pub fn count_f64(count: usize) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

/// Positional agreement ratio `matched / measured`, returning `1.0` when
/// `measured == 0` ([FUSED-CONTENT-GATE]).
#[must_use]
pub fn agreement_ratio(matched: usize, measured: usize) -> f64 {
    if measured == 0 {
        return VACUOUS_AGREEMENT;
    }
    count_f64(matched) / count_f64(measured)
}

/// Largest number of measured disagreements across `positions` authored slots
/// that can still clear `floor` under [`agreement_ratio`]
/// ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
///
/// Uses the gate's own [`agreement_ratio`] directly so floating-point rounding
/// can never open a gap between the gate and the index.
#[must_use]
pub fn max_disagreements(positions: usize, floor: f64) -> usize {
    (0..=positions)
        .rev()
        .find(|&disagree| agreement_ratio(positions.saturating_sub(disagree), positions) >= floor)
        .unwrap_or(0)
}

/// Smooth evidence-mass weight `anchors / (anchors + RENAME_EVIDENCE_HALF_MASS)`
/// evaluated as a `const fn` over `u32` anchor counts.
#[must_use]
pub const fn anchor_weight_u32(anchors: u32) -> f64 {
    let mass = u32_to_f64(anchors);
    mass / (mass + RENAME_EVIDENCE_HALF_MASS)
}

/// Smooth evidence-mass weight `anchors / (anchors + RENAME_EVIDENCE_HALF_MASS)`.
#[must_use]
pub fn anchor_weight(anchors: usize) -> f64 {
    anchor_weight_u32(u32::try_from(anchors).unwrap_or(u32::MAX))
}

/// Mass discount applied to one pair's rename proof: certified at `1.0` when
/// `consistency >= 1.0` and `anchor_weight(anchors) >= support_floor`.
#[must_use]
pub fn evidence_weight(consistency: f64, anchors: usize, support_floor: f64) -> f64 {
    let weight = anchor_weight(anchors);
    if consistency >= 1.0 && weight >= support_floor {
        return 1.0;
    }
    weight
}

/// Smallest integer anchor count `a <= u32::MAX` for which
/// `anchor_weight_u32(a) >= floor` (`Some(10)` at `floor = 0.70`, since
/// `9/13 < 0.70 <= 10/14`). Returns `None` when `floor` is `NaN`, `>= 1.0`, or
/// unreachable within `u32::MAX` anchors (`O(log u32::MAX)`, always terminates).
#[must_use]
pub const fn min_anchor_count_for_floor(floor: f64) -> Option<u32> {
    if floor.is_nan() {
        return None;
    }
    if floor <= 0.0 {
        return Some(0);
    }
    if !(floor < 1.0) || anchor_weight_u32(u32::MAX) < floor {
        return None;
    }
    let mut low = 1_u32;
    let mut high = u32::MAX;
    while low < high {
        let mid = low.saturating_add(high.saturating_sub(low) / 2);
        if anchor_weight_u32(mid) >= floor {
            high = mid;
        } else {
            low = mid.saturating_add(1);
        }
    }
    Some(low)
}

/// A text's distinct 8-byte shingles, strictly sorted and deduplicated
/// ([FUSED-CONTENT-GATE-LITERAL-BOUND]).
#[must_use]
pub fn shingles(text: &[u8]) -> Vec<u64> {
    let mut distinct: Vec<u64> = text
        .windows(SHINGLE_BYTES)
        .filter_map(|window| window.try_into().ok().map(u64::from_le_bytes))
        .collect();
    distinct.sort_unstable();
    distinct.dedup();
    distinct
}

/// Jaccard overlap of two strictly-sorted, deduplicated `u64` shingle sets
/// ([FUSED-CONTENT-GATE-LITERAL-BOUND]).
#[must_use]
pub fn shingle_overlap(left: &[u64], right: &[u64]) -> f64 {
    let shared = sorted_u64_intersection_count(left, right);
    let union = left
        .len()
        .saturating_add(right.len())
        .saturating_sub(shared);
    if union == 0 {
        return 0.0;
    }
    count_f64(shared) / count_f64(union)
}

/// Two-pointer intersection cardinality over strictly-sorted `u64` slices.
fn sorted_u64_intersection_count(left: &[u64], right: &[u64]) -> usize {
    let (mut left_idx, mut right_idx, mut shared) = (0_usize, 0_usize, 0_usize);
    while let (Some(&left_item), Some(&right_item)) = (left.get(left_idx), right.get(right_idx)) {
        match left_item.cmp(&right_item) {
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

/// Whether two sorted distinct shingle sets clear `floor`.
#[must_use]
pub fn shingles_clear_floor(left: &[u64], right: &[u64], floor: f64) -> bool {
    shingle_overlap(left, right) >= floor
}

/// Minimum shared elements a set of size `set_len` must overlap with any
/// Jaccard-`>= floor` partner (`shared / set_len >= floor`, since `union >= set_len`).
#[must_use]
pub fn min_jaccard_overlap(set_len: usize, floor: f64) -> usize {
    if set_len == 0 || floor <= 0.0 {
        return 0;
    }
    (1..=set_len)
        .find(|&shared| count_f64(shared) / count_f64(set_len) >= floor)
        .unwrap_or(set_len)
}

/// Prefix length `set_len - min_jaccard_overlap(set_len, floor) + 1` guaranteed
/// by pigeonhole to intersect any Jaccard-`>= floor` partner
/// (`proofs/RecoveryIndex.lean` `jaccard_implies_min_overlap` +
/// `prefix_filter_ordered_asym`).
#[must_use]
pub fn prefix_len_for_jaccard(set_len: usize, floor: f64) -> usize {
    let need = min_jaccard_overlap(set_len, floor);
    if need == 0 {
        0
    } else {
        set_len.saturating_sub(need).saturating_add(1)
    }
}

/// Binary search for undirected edge `(left, right)` in a slice sorted by
/// `(lo, hi)` ([FUSED-CANDIDATE-BUCKET-RECOVERY]).
#[must_use]
pub fn candidate_exists_sorted<T>(
    existing: &[T],
    left: usize,
    right: usize,
    endpoints: impl Fn(&T) -> (usize, usize),
) -> bool {
    let key = (left.min(right), left.max(right));
    existing.binary_search_by_key(&key, endpoints).is_ok()
}

/// Returns `(prefix_len, suffix_len)` of the longest common prefix and
/// non-overlapping longest common suffix of `left` and `right`.
#[must_use]
pub fn common_affix_lens(left: &[u8], right: &[u8]) -> (usize, usize) {
    let prefix = left
        .iter()
        .zip(right)
        .take_while(|(from, to)| from == to)
        .count();
    let suffix = left
        .iter()
        .rev()
        .zip(right.iter().rev())
        .take_while(|(from, to)| from == to)
        .count()
        .min(left.len().saturating_sub(prefix))
        .min(right.len().saturating_sub(prefix));
    (prefix, suffix)
}

/// The two byte slices with their longest common prefix and longest common
/// suffix removed: what a substitution actually replaced.
#[must_use]
pub fn strip_common_affixes<'a>(left: &'a [u8], right: &'a [u8]) -> (&'a [u8], &'a [u8]) {
    let (prefix, suffix) = common_affix_lens(left, right);
    let left_core = left
        .get(prefix..left.len().saturating_sub(suffix))
        .unwrap_or_default();
    let right_core = right
        .get(prefix..right.len().saturating_sub(suffix))
        .unwrap_or_default();
    (left_core, right_core)
}

/// Boundary witnesses for a pair of distinct identifier leaves `(first, second)`
/// in one member: returns `(len_diff, [start_first, end_first, start_second, end_second])`.
///
/// By `proofs/RecoveryIndex.lean` `transformation_sibling_len_diff` and
/// `transformation_sibling_nonempty_affix`, if two members' aligned pairs
/// `(a1, b1) != (a2, b2)` share the same stripped core, then `len_diff` is
/// equal AND at least one of the 4 boundary `(side, byte)` tags matches.
#[must_use]
pub fn sibling_boundary_witnesses(first: &[u8], second: &[u8]) -> (i64, [Option<(u8, u8)>; 4]) {
    let first_len = i64::try_from(first.len()).unwrap_or(i64::MAX);
    let second_len = i64::try_from(second.len()).unwrap_or(i64::MAX);
    let len_diff = first_len.saturating_sub(second_len);
    let tags = [
        first.first().map(|&byte| (0_u8, byte)),
        first.last().map(|&byte| (1_u8, byte)),
        second.first().map(|&byte| (2_u8, byte)),
        second.last().map(|&byte| (3_u8, byte)),
    ];
    (len_diff, tags)
}

/// True for a byte that continues an identifier-like word: ASCII alphanumerics,
/// `_`, and every non-ASCII UTF-8 byte ([REPAIR-RENAME-LITERAL-ECHO]).
#[must_use]
pub const fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
}

/// True when `[start, start + len)` is delimited on both sides by a non-word
/// byte ([REPAIR-RENAME-LITERAL-ECHO]).
#[must_use]
pub fn at_symbol_boundary(bytes: &[u8], start: usize, len: usize) -> bool {
    let before = start.checked_sub(1).and_then(|index| bytes.get(index));
    let after = bytes.get(start.saturating_add(len));
    !before.is_some_and(|byte| is_word_byte(*byte))
        && !after.is_some_and(|byte| is_word_byte(*byte))
}

/// First byte offset of `needle` in `haystack`, or `None` when absent or empty.
#[must_use]
pub fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// True when `needle` occurs at least once inside `haystack` delimited on both
/// sides by non-word bytes ([REPAIR-RENAME-LITERAL-ECHO]).
#[must_use]
pub fn contains_at_symbol_boundary(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let last_start = haystack.len().saturating_sub(needle.len());
    (0..=last_start).any(|start| {
        haystack.get(start..start.saturating_add(needle.len())) == Some(needle)
            && at_symbol_boundary(haystack, start, needle.len())
    })
}

#[cfg(test)]
mod tests {
    use super::{
        agreement_ratio, anchor_weight, candidate_exists_sorted, contains_at_symbol_boundary,
        evidence_weight, max_disagreements, min_anchor_count_for_floor, prefix_len_for_jaccard,
        shingles, shingles_clear_floor, sibling_boundary_witnesses, strip_common_affixes,
        u32_to_f64,
    };

    const SUPPORT_FLOOR: f64 = 0.70;
    const MIN_ANCHORS_AT_SUPPORT: Option<u32> = min_anchor_count_for_floor(SUPPORT_FLOOR);

    #[test]
    fn max_disagreements_and_anchor_floor_match_gate_constants() {
        assert_eq!(max_disagreements(0, SUPPORT_FLOOR), 0);
        assert_eq!(max_disagreements(6, SUPPORT_FLOOR), 1);
        assert_eq!(max_disagreements(10, SUPPORT_FLOOR), 3);
        assert!(agreement_ratio(7, 10) >= SUPPORT_FLOOR);
        assert!(agreement_ratio(6, 10) < SUPPORT_FLOOR);

        // Compile-time const fn evaluation pinned at 9, 10, 11.
        assert_eq!(MIN_ANCHORS_AT_SUPPORT, Some(10));
        assert!(anchor_weight(9) < SUPPORT_FLOOR);
        assert!(anchor_weight(10) >= SUPPORT_FLOOR);
        assert!(anchor_weight(11) >= SUPPORT_FLOOR);
        assert!((evidence_weight(1.0, 10, SUPPORT_FLOOR) - 1.0).abs() < f64::EPSILON);
        assert!(evidence_weight(1.0, 9, SUPPORT_FLOOR) < SUPPORT_FLOOR);

        // Unreachable / boundary floors terminate immediately with Option.
        assert_eq!(min_anchor_count_for_floor(0.0), Some(0));
        assert_eq!(min_anchor_count_for_floor(-0.5), Some(0));
        assert_eq!(min_anchor_count_for_floor(1.0), None);
        assert_eq!(min_anchor_count_for_floor(1.5), None);
        assert_eq!(min_anchor_count_for_floor(f64::NAN), None);
        assert_eq!(min_anchor_count_for_floor(f64::INFINITY), None);
        assert_eq!(min_anchor_count_for_floor(0.999_999_999_9), None);

        for sample in [0_u32, 1, 9, 10, 11, 65_535, 1_000_000, u32::MAX] {
            assert_eq!(u32_to_f64(sample).to_bits(), f64::from(sample).to_bits());
        }
    }

    #[test]
    fn jaccard_prefix_shingles_and_symbol_boundary_agree() {
        let left = [1_u64, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        let right = [1_u64, 2, 3, 4, 5, 6, 7, 8, 11];
        assert!(shingles_clear_floor(&left, &right, SUPPORT_FLOOR));
        assert_eq!(prefix_len_for_jaccard(10, SUPPORT_FLOOR), 4);
        assert_eq!(prefix_len_for_jaccard(0, SUPPORT_FLOOR), 0);
        assert!(shingles(b"short").is_empty());
        assert_eq!(shingles(b"12345678").len(), 1);
        assert!(contains_at_symbol_boundary(
            b"\"OrderService\"",
            b"OrderService"
        ));
        assert!(!contains_at_symbol_boundary(b"\"banana\"", b"a"));
    }

    #[test]
    fn candidate_exists_and_sibling_witnesses_match_contract() {
        let edges = [(0_usize, 3_usize), (1, 4), (2, 5)];
        assert!(candidate_exists_sorted(&edges, 3, 0, |&pair| pair));
        assert!(!candidate_exists_sorted(&edges, 1, 5, |&pair| pair));

        let a1 = b"STREAM_TLSv1_0";
        let b1 = b"CURL_TLSv1_0";
        let a2 = b"STREAM_TLSv1_1";
        let b2 = b"CURL_TLSv1_1";
        assert_eq!(strip_common_affixes(a1, b1), strip_common_affixes(a2, b2));
        let (da, wa) = sibling_boundary_witnesses(a1, a2);
        let (db, wb) = sibling_boundary_witnesses(b1, b2);
        assert_eq!(da, db);
        assert!(wa
            .iter()
            .zip(wb.iter())
            .any(|(left, right)| left.is_some() && left == right));
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::{
        agreement_ratio, anchor_weight, anchor_weight_u32, candidate_exists_sorted,
        evidence_weight, max_disagreements, min_anchor_count_for_floor, min_jaccard_overlap,
        prefix_len_for_jaccard, shingles_clear_floor, sibling_boundary_witnesses,
        strip_common_affixes, u32_to_f64,
    };

    /// Support floor under verification.
    const SUPPORT_FLOOR: f64 = 0.70;
    /// Maximum frontier positions verified in `max_disagreements_is_exact`.
    const MAX_POSITIONS: usize = 64;
    /// Bitmask upper bound (`2^6`) for `prefix_shingle_count_sound`.
    const MASK_BOUND: u8 = 64;

    /// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] `max_disagreements(p, 0.70)`
    /// is exact and monotone on real IEEE-754 `f64` `agreement_ratio` for every
    /// `0 <= m <= p <= 64`.
    #[kani::proof]
    #[kani::unwind(66)]
    fn max_disagreements_is_exact() {
        let positions: usize = kani::any();
        let measured: usize = kani::any();
        kani::assume(positions <= MAX_POSITIONS && measured <= positions);
        kani::cover!(positions == MAX_POSITIONS);
        let d_all = max_disagreements(positions, SUPPORT_FLOOR);
        let d_meas = max_disagreements(measured, SUPPORT_FLOOR);
        assert!(d_all <= positions);
        assert!(d_meas <= d_all);
        assert!(agreement_ratio(positions - d_all, positions) >= SUPPORT_FLOOR);
        if d_all < positions {
            assert!(agreement_ratio(positions - d_all - 1, positions) < SUPPORT_FLOOR);
        }
    }

    /// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] `u32_to_f64` matches
    /// `f64::from` bit-for-bit across all `u32`, `min_anchor_count_for_floor`
    /// returns `None` at `1.0`, and any `anchors < min_anchors` fails
    /// `coverage * evidence_weight(coverage, anchors, 0.70) >= 0.70`.
    #[kani::proof]
    #[kani::unwind(34)]
    fn min_anchor_count_for_floor_exact() {
        let sample: u32 = kani::any();
        assert_eq!(u32_to_f64(sample).to_bits(), f64::from(sample).to_bits());
        assert_eq!(min_anchor_count_for_floor(1.0), None);

        let Some(min_anchors) = min_anchor_count_for_floor(SUPPORT_FLOOR) else {
            panic!("0.70 floor must have a finite anchor count");
        };
        assert!(anchor_weight_u32(min_anchors) >= SUPPORT_FLOOR);
        assert!(min_anchors > 0 && anchor_weight_u32(min_anchors - 1) < SUPPORT_FLOOR);

        let anchors_u32: u32 = kani::any();
        kani::assume(anchors_u32 < min_anchors);
        let anchors = usize::try_from(anchors_u32).unwrap_or(0);
        let cov_num: u8 = kani::any();
        kani::assume(cov_num <= 10);
        let coverage = f64::from(cov_num) / 10.0;
        let score = coverage * evidence_weight(coverage, anchors, SUPPORT_FLOOR);
        assert!(score < SUPPORT_FLOOR);
        assert!(anchor_weight(usize::try_from(min_anchors).unwrap_or(0)) >= SUPPORT_FLOOR);
    }

    /// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] For every sorted subset
    /// pair over `{0..6}`, `shingles_clear_floor(left, right, 0.70)` implies
    /// both sides share at least `min_jaccard_overlap` elements and the prefix
    /// of length `prefix_len_for_jaccard` leaves strictly fewer than `need`
    /// elements outside.
    #[kani::proof]
    #[kani::unwind(8)]
    fn prefix_shingle_count_sound() {
        let m1: u8 = kani::any();
        let m2: u8 = kani::any();
        kani::assume(m1 < MASK_BOUND && m2 < MASK_BOUND);
        kani::cover!(m1 == MASK_BOUND - 1);
        let mut b1 = [0_u64; 6];
        let mut b2 = [0_u64; 6];
        let (mut l1, mut l2) = (0_usize, 0_usize);
        for bit in 0_u8..6 {
            if (m1 & (1_u8 << bit)) != 0 {
                if let Some(slot) = b1.get_mut(l1) {
                    *slot = u64::from(bit);
                    l1 += 1;
                }
            }
            if (m2 & (1_u8 << bit)) != 0 {
                if let Some(slot) = b2.get_mut(l2) {
                    *slot = u64::from(bit);
                    l2 += 1;
                }
            }
        }
        let left = b1.get(..l1).unwrap_or(&[]);
        let right = b2.get(..l2).unwrap_or(&[]);
        if shingles_clear_floor(left, right, SUPPORT_FLOOR) {
            let shared = super::sorted_u64_intersection_count(left, right);
            let need_l = min_jaccard_overlap(l1, SUPPORT_FLOOR);
            let need_r = min_jaccard_overlap(l2, SUPPORT_FLOOR);
            assert!(need_l >= 1 && need_r >= 1);
            assert!(shared >= need_l && shared >= need_r);
            let pref_l = prefix_len_for_jaccard(l1, SUPPORT_FLOOR);
            let pref_r = prefix_len_for_jaccard(l2, SUPPORT_FLOOR);
            assert!(l1 - pref_l < need_l && l2 - pref_r < need_r);
        }
    }

    /// [FUSED-CANDIDATE-BUCKET-RECOVERY] Binary search over a sorted pair list
    /// matches linear scan identically for every undirected query `(left, right)`.
    #[kani::proof]
    #[kani::unwind(6)]
    fn candidate_exists_matches_linear_scan() {
        let p0: (usize, usize) = (kani::any(), kani::any());
        let p1: (usize, usize) = (kani::any(), kani::any());
        let p2: (usize, usize) = (kani::any(), kani::any());
        let p3: (usize, usize) = (kani::any(), kani::any());
        kani::assume(p0.0 < 8 && p0.1 < 8 && p0.0 <= p0.1);
        kani::assume(p1.0 < 8 && p1.1 < 8 && p1.0 <= p1.1);
        kani::assume(p2.0 < 8 && p2.1 < 8 && p2.0 <= p2.1);
        kani::assume(p3.0 < 8 && p3.1 < 8 && p3.0 <= p3.1);
        kani::assume(p0 <= p1 && p1 <= p2 && p2 <= p3);

        let len: usize = kani::any();
        kani::assume(len <= 4);
        let all = [p0, p1, p2, p3];
        let existing = all.get(..len).unwrap_or(&[]);

        let q_left: usize = kani::any();
        let q_right: usize = kani::any();
        kani::assume(q_left < 8 && q_right < 8);
        let key = (q_left.min(q_right), q_left.max(q_right));
        let linear = existing.iter().any(|&pair| pair == key);
        let binary = candidate_exists_sorted(existing, q_left, q_right, |&pair| pair);
        assert_eq!(binary, linear);
    }

    /// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] For any two distinct
    /// substituted identifier pairs `(a1, b1) != (a2, b2)` (lengths `<= 4`)
    /// sharing the same `strip_common_affixes` core, `sibling_boundary_witnesses`
    /// produces equal `len_diff` and at least one matching `(side, byte)` witness.
    #[kani::proof]
    #[kani::unwind(6)]
    fn transformation_sibling_boundary_sound() {
        let a1_buf: [u8; 4] = kani::any();
        let b1_buf: [u8; 4] = kani::any();
        let a2_buf: [u8; 4] = kani::any();
        let b2_buf: [u8; 4] = kani::any();
        let (la1, lb1, la2, lb2): (usize, usize, usize, usize) =
            (kani::any(), kani::any(), kani::any(), kani::any());
        kani::assume(la1 <= 4 && lb1 <= 4 && la2 <= 4 && lb2 <= 4);
        let a1 = a1_buf.get(..la1).unwrap_or(&[]);
        let b1 = b1_buf.get(..lb1).unwrap_or(&[]);
        let a2 = a2_buf.get(..la2).unwrap_or(&[]);
        let b2 = b2_buf.get(..lb2).unwrap_or(&[]);
        kani::assume(a1 != b1 && a2 != b2 && (a1 != a2 || b1 != b2));

        if strip_common_affixes(a1, b1) == strip_common_affixes(a2, b2) {
            let (da, wa) = sibling_boundary_witnesses(a1, a2);
            let (db, wb) = sibling_boundary_witnesses(b1, b2);
            assert_eq!(da, db);
            let [wa0, wa1, wa2, wa3] = wa;
            let [wb0, wb1, wb2, wb3] = wb;
            let matched = (wa0.is_some() && wa0 == wb0)
                || (wa1.is_some() && wa1 == wb1)
                || (wa2.is_some() && wa2 == wb2)
                || (wa3.is_some() && wa3 == wb3);
            assert!(matched);
        }
    }
}

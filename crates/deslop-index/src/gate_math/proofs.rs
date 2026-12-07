//! Kani formal verification harnesses for [`crate::gate_math`]
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).

use super::{
    agreement_ratio, anchor_weight, anchor_weight_u32, candidate_exists_sorted, evidence_weight,
    literal_text, max_disagreements, min_anchor_count_for_floor, min_jaccard_overlap,
    prefix_len_for_jaccard, shingles_clear_floor, sibling_boundary_witnesses, strip_common_affixes,
    u32_to_f64, LiteralText, NEWLINE,
};

/// Support floor under verification.
const SUPPORT_FLOOR: f64 = 0.70;
/// Maximum frontier positions verified in `max_disagreements_is_exact`.
const MAX_POSITIONS: usize = 64;
/// Bitmask upper bound (`2^6`) for `prefix_shingle_count_sound`.
const MASK_BOUND: u8 = 64;
/// Maximum byte length verified exhaustively over `{a, b, \n}` for `literal_text`.
const LITERAL_MAX_LEN: usize = 9;

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] For all `m <= P <= 64` and
/// `d <= m`, `agreement_ratio(m - d, m) >= 0.70` implies
/// `d <= max_disagreements(P, 0.70)`, and `max_disagreements(P, 0.70)` is tight.
#[kani::proof]
#[kani::unwind(9)]
fn max_disagreements_is_exact() {
    let positions: usize = kani::any();
    let measured: usize = kani::any();
    let disagree: usize = kani::any();
    kani::assume(positions <= MAX_POSITIONS && measured <= positions && disagree <= measured);
    kani::cover!(positions == MAX_POSITIONS);
    let max_d = max_disagreements(positions, SUPPORT_FLOOR);
    assert!(max_d <= positions);
    assert!(agreement_ratio(positions - max_d, positions) >= SUPPORT_FLOOR);
    if max_d < positions {
        assert!(agreement_ratio(positions - max_d - 1, positions) < SUPPORT_FLOOR);
    }
    if agreement_ratio(measured - disagree, measured) >= SUPPORT_FLOOR {
        assert!(disagree <= max_d);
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
    let min_u32 = u32::try_from(min_anchors).unwrap_or(u32::MAX);
    assert!(anchor_weight_u32(min_u32) >= SUPPORT_FLOOR);
    assert!(min_u32 > 0 && anchor_weight_u32(min_u32 - 1) < SUPPORT_FLOOR);

    let anchors: usize = kani::any();
    kani::assume(anchors < min_anchors);
    let cov_num: u8 = kani::any();
    kani::assume(cov_num <= 10);
    let coverage = f64::from(cov_num) / 10.0;
    let score = coverage * evidence_weight(coverage, anchors, SUPPORT_FLOOR);
    assert!(score < SUPPORT_FLOOR);
    assert!(anchor_weight(min_anchors) >= SUPPORT_FLOOR);
}

/// Verifies the literal-key soundness obligation on one concrete-length pair
/// `(left, right)` so CBMC constant-folds `len <= 9` and skips unreachable `shingles`.
fn assert_literal_pair_sound(left: &[u8], right: &[u8]) -> LiteralText {
    let verdict = literal_text(left, right, SUPPORT_FLOOR);
    if verdict == LiteralText::Different {
        return verdict;
    }
    let both_unusable = left.contains(&NEWLINE) && right.contains(&NEWLINE);
    if both_unusable || left == right {
        return verdict;
    }
    let (lb, ll) = super::short_shingles_buf(left);
    let (rb, rl) = super::short_shingles_buf(right);
    assert!(ll >= 1 && rl >= 1);
    let pref_l = prefix_len_for_jaccard(ll, SUPPORT_FLOOR);
    let pref_r = prefix_len_for_jaccard(rl, SUPPORT_FLOOR);
    let [la, lb1] = lb;
    let [ra, rb1] = rb;
    let l0 = pref_l >= 1;
    let l1 = pref_l >= 2 && ll >= 2;
    let r0 = pref_r >= 1;
    let r1 = pref_r >= 2 && rl >= 2;
    let hits = (l0 && r0 && la == ra)
        || (l0 && r1 && la == rb1)
        || (l1 && r0 && lb1 == ra)
        || (l1 && r1 && lb1 == rb1);
    assert!(hits);
    verdict
}

/// Dispatches a fixed-length `right` subslice to [`assert_literal_pair_sound`].
fn check_with_right_len(
    left: &[u8],
    right_buf: &[u8; LITERAL_MAX_LEN],
    right_len: usize,
) -> LiteralText {
    match right_len {
        0 => assert_literal_pair_sound(left, right_buf.split_at(0).0),
        1 => assert_literal_pair_sound(left, right_buf.split_at(1).0),
        2 => assert_literal_pair_sound(left, right_buf.split_at(2).0),
        3 => assert_literal_pair_sound(left, right_buf.split_at(3).0),
        4 => assert_literal_pair_sound(left, right_buf.split_at(4).0),
        5 => assert_literal_pair_sound(left, right_buf.split_at(5).0),
        6 => assert_literal_pair_sound(left, right_buf.split_at(6).0),
        7 => assert_literal_pair_sound(left, right_buf.split_at(7).0),
        8 => assert_literal_pair_sound(left, right_buf.split_at(8).0),
        _ => assert_literal_pair_sound(left, right_buf.split_at(9).0),
    }
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] For every pair of texts over
/// `{a, b, \n}` up to 9 bytes, `literal_text(a, b, 0.70) != Different` implies
/// either both contain `\n` (`Documents`/unusable), or `a == b` (`PosKey`), or
/// their sorted shingle prefixes intersect (`PosLiteralShingle`).
#[kani::proof]
#[kani::unwind(11)]
fn literal_keys_sound_for_real_literal_text() {
    let mut left_buf = [b'a'; LITERAL_MAX_LEN];
    let mut right_buf = [b'a'; LITERAL_MAX_LEN];
    let left_len: usize = kani::any();
    let right_len: usize = kani::any();
    kani::assume(left_len <= LITERAL_MAX_LEN && right_len <= LITERAL_MAX_LEN);
    for slot in &mut left_buf {
        let code: u8 = kani::any();
        kani::assume(code < 3);
        *slot = match code {
            0 => b'a',
            1 => b'b',
            _ => NEWLINE,
        };
    }
    for slot in &mut right_buf {
        let code: u8 = kani::any();
        kani::assume(code < 3);
        *slot = match code {
            0 => b'a',
            1 => b'b',
            _ => NEWLINE,
        };
    }
    let verdict = match left_len {
        0 => check_with_right_len(left_buf.split_at(0).0, &right_buf, right_len),
        1 => check_with_right_len(left_buf.split_at(1).0, &right_buf, right_len),
        2 => check_with_right_len(left_buf.split_at(2).0, &right_buf, right_len),
        3 => check_with_right_len(left_buf.split_at(3).0, &right_buf, right_len),
        4 => check_with_right_len(left_buf.split_at(4).0, &right_buf, right_len),
        5 => check_with_right_len(left_buf.split_at(5).0, &right_buf, right_len),
        6 => check_with_right_len(left_buf.split_at(6).0, &right_buf, right_len),
        7 => check_with_right_len(left_buf.split_at(7).0, &right_buf, right_len),
        8 => check_with_right_len(left_buf.split_at(8).0, &right_buf, right_len),
        _ => check_with_right_len(left_buf.split_at(9).0, &right_buf, right_len),
    };
    kani::cover!(verdict == LiteralText::Documents && left_len <= 4 && right_len <= 4);
    kani::cover!(verdict == LiteralText::NearCopies && left_len == LITERAL_MAX_LEN);
    kani::cover!(verdict == LiteralText::Different);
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

//! Unit tests for [`crate::gate_math`].

use super::{
    agreement_ratio, anchor_weight, candidate_exists_sorted, contains_at_symbol_boundary,
    evidence_weight, literal_text, max_disagreements, min_anchor_count_for_floor,
    prefix_len_for_jaccard, shingles, shingles_clear_floor, sibling_boundary_witnesses,
    strip_common_affixes, u32_to_f64, LiteralText, NEWLINE,
};

const SUPPORT_FLOOR: f64 = 0.70;
const MIN_ANCHORS_AT_SUPPORT: Option<usize> = min_anchor_count_for_floor(SUPPORT_FLOOR);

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
    assert_eq!(shingles(b"short"), Vec::<u64>::new());
    assert_eq!(shingles(b"12345678").len(), 1);
    assert_eq!(shingles(b"123456789").len(), 2);
    assert_eq!(shingles(b"aaaaaaaaa").len(), 1);
    assert!(contains_at_symbol_boundary(
        b"\"OrderService\"",
        b"OrderService"
    ));
    assert!(!contains_at_symbol_boundary(b"\"banana\"", b"a"));
    assert_eq!(
        literal_text(b"`a\n`", b"`b\n`", SUPPORT_FLOOR),
        LiteralText::Documents
    );
    assert_eq!(
        literal_text(b"a", b"b", SUPPORT_FLOOR),
        LiteralText::Different
    );
    assert_eq!(
        literal_text(&[b'a', NEWLINE], &[b'b', NEWLINE], SUPPORT_FLOOR),
        LiteralText::Documents
    );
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

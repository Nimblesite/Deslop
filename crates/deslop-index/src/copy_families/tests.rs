//! Unit, exhaustive-bounded, and scaling tests for [`super`].

use std::collections::BTreeSet;

use super::{
    edited_copy_families_indexed, edited_copy_families_pairwise_sorted,
    edited_copy_families_sorted, mostly_shared_sorted, sets_are_copies_indexed,
    sets_are_copies_sorted, some_pair_copied_across_groups, some_pair_copied_indexed,
    some_pair_copied_sorted, sorted_from_mask_6,
};

fn set_of<'a>(items: &[&'a str]) -> BTreeSet<&'a str> {
    items.iter().copied().collect()
}

/// Pins the exact non-ascending merge order from the pairwise algorithm:
/// rows 0{abcd}, 1{wxyz}, 2{skip}, 3{abce}, 4{wxyq}, 5{abcwxy} -> `[0, 3, 1, 4, 5]`.
#[test]
fn preserves_exact_pairwise_family_and_member_order() {
    let sets = vec![
        set_of(&["a", "b", "c", "d"]),
        set_of(&["w", "x", "y", "z"]),
        set_of(&["only_one"]),
        set_of(&["a", "b", "c", "e"]),
        set_of(&["w", "x", "y", "q"]),
        set_of(&["a", "b", "c", "w", "x", "y"]),
    ];
    let sorted: Vec<Vec<&str>> = sets.iter().map(|s| s.iter().copied().collect()).collect();
    let refs: Vec<&[&str]> = sorted.iter().map(Vec::as_slice).collect();
    let expected = edited_copy_families_pairwise_sorted(&refs);
    let actual = edited_copy_families_indexed(&sets);
    assert_eq!(expected, vec![vec![0, 3, 1, 4, 5]]);
    assert_eq!(actual.families, expected);
}

/// Pins the exact out-of-order merge witness over 6 elements:
/// `{0,1,2,3}, {2,3,4,5}, {0,1,2,4}, {1,2,3,4}` -> pairwise `[[1, 0, 2, 3]]`
/// (row 0 and row 1 are non-copy, row 2 merges into 0 moving `[0, 2]` past `[1]`,
/// then row 3 bridges `[1]` and `[0, 2]` -> `[1, 0, 2, 3]`).
#[test]
fn preserves_out_of_order_six_element_bridge_witness() {
    let s0 = [0_u8, 1, 2, 3];
    let s1 = [2_u8, 3, 4, 5];
    let s2 = [0_u8, 1, 2, 4];
    let s3 = [1_u8, 2, 3, 4];
    let input = [s0.as_slice(), s1.as_slice(), s2.as_slice(), s3.as_slice()];
    let pairwise = edited_copy_families_pairwise_sorted(&input);
    let indexed = edited_copy_families_sorted(&input);
    assert_eq!(pairwise, vec![vec![1, 0, 2, 3]]);
    assert_eq!(indexed.families, pairwise);
}

/// Exhaustive bounded test over a non-vacuous 6-element universe: every subset
/// of size 0, 4, 5, or 6 (`1 + 15 + 6 + 1 = 23` subsets; 90/484 eligible pairs
/// are non-copies) across ALL `23^4 = 279,841` ordered 4-tuples, verifying exact
/// family/order equality, unrestricted and cross-group `some_pair_copied`, and
/// `sets_are_copies` against the pairwise reference.
#[test]
fn exhaustive_bounded_domain_6elem_all_279841_4tuples_matches_pairwise() {
    let subsets: Vec<Vec<u8>> = (0_u8..64)
        .map(|mask| {
            let (buf, len) = sorted_from_mask_6(mask);
            buf.get(..len).unwrap_or(&[]).to_vec()
        })
        .filter(|set| set.is_empty() || set.len() >= 4)
        .collect();
    assert_eq!(subsets.len(), 23);
    let non_copy_eligible = subsets
        .iter()
        .filter(|s| s.len() >= 4)
        .flat_map(|a| {
            subsets
                .iter()
                .filter(|s| s.len() >= 4)
                .filter(move |b| !mostly_shared_sorted(a, b))
        })
        .count();
    assert_eq!(non_copy_eligible, 90);
    let group_patterns: [[u8; 4]; 3] = [[0, 0, 1, 1], [0, 1, 0, 1], [0, 1, 1, 0]];
    for a in &subsets {
        for b in &subsets {
            for c in &subsets {
                for d in &subsets {
                    let input = [a.as_slice(), b.as_slice(), c.as_slice(), d.as_slice()];
                    let indexed = edited_copy_families_sorted(&input);
                    let pairwise = edited_copy_families_pairwise_sorted(&input);
                    assert_eq!(indexed.families, pairwise);
                    assert_eq!(
                        some_pair_copied_sorted(&input, None::<&dyn Fn(usize) -> usize>).matched,
                        !pairwise.is_empty()
                    );
                    let pairs = [
                        (0_usize, 1_usize, mostly_shared_sorted(a, b)),
                        (0, 2, mostly_shared_sorted(a, c)),
                        (0, 3, mostly_shared_sorted(a, d)),
                        (1, 2, mostly_shared_sorted(b, c)),
                        (1, 3, mostly_shared_sorted(b, d)),
                        (2, 3, mostly_shared_sorted(c, d)),
                    ];
                    let all_pairwise = pairs.iter().all(|(_, _, ok)| *ok);
                    assert_eq!(sets_are_copies_sorted(&input).matched, all_pairwise);
                    for groups in group_patterns {
                        let group_fn = |idx: usize| groups.get(idx).copied().unwrap_or(0);
                        let expected_cross = pairs
                            .iter()
                            .any(|&(left, right, ok)| ok && group_fn(left) != group_fn(right));
                        assert_eq!(
                            some_pair_copied_sorted(&input, Some(&group_fn)).matched,
                            expected_cross
                        );
                    }
                }
            }
        }
    }
}

/// Differential test exceeding every inline threshold (`> 16` rows and `> 16`
/// distinct strings, forcing heap `InlineVec` and `FnvMap` spill in `P`, `F`,
/// and `exact_first`):
/// 1. All 22 eligible 6-element subsets (`len >= 4`, no empty set so
///    `sets_are_copies` exercises common-core, pigeonhole, and `check_all_pairs`)
///    in forward, reversed, and interleaved orders.
/// 2. Four shifted 6-element blocks (24 distinct strings, `6k..6k+6`) plus
///    cross-block bridges (`{0,1,2,6,7,8}`, `{6,7,8,12,13,14}`, `{12,13,14,18,19,20}`).
#[test]
fn heap_spill_differential_over_all_23_six_element_subsets_matches_pairwise() {
    let eligible_only: Vec<Vec<u8>> = (0_u8..64)
        .map(|mask| {
            let (buf, len) = sorted_from_mask_6(mask);
            buf.get(..len).unwrap_or(&[]).to_vec()
        })
        .filter(|set| set.len() >= 4)
        .collect();
    assert_eq!(eligible_only.len(), 22);
    let mut reversed = eligible_only.clone();
    reversed.reverse();
    let mut interleaved = Vec::with_capacity(eligible_only.len().saturating_mul(2));
    for (fwd, rev) in eligible_only.iter().zip(reversed.iter()) {
        interleaved.push(fwd.clone());
        interleaved.push(rev.clone());
    }
    let mut multi_vocab: Vec<Vec<u8>> = Vec::new();
    for block in 0_u8..4 {
        let offset = block.saturating_mul(6);
        for row in &eligible_only {
            multi_vocab.push(row.iter().map(|&x| x.saturating_add(offset)).collect());
        }
    }
    multi_vocab.push(vec![0, 1, 2, 6, 7, 8]);
    multi_vocab.push(vec![6, 7, 8, 12, 13, 14]);
    multi_vocab.push(vec![12, 13, 14, 18, 19, 20]);

    for order in [&eligible_only, &reversed, &interleaved, &multi_vocab] {
        let refs: Vec<&[u8]> = order.iter().map(Vec::as_slice).collect();
        let indexed = edited_copy_families_sorted(&refs);
        let pairwise = edited_copy_families_pairwise_sorted(&refs);
        assert_eq!(indexed.families, pairwise);
        assert_eq!(
            some_pair_copied_sorted(&refs, None::<&dyn Fn(usize) -> usize>).matched,
            !pairwise.is_empty()
        );
        let all_pairwise = refs.iter().enumerate().all(|(i, left)| {
            refs.iter()
                .skip(i.saturating_add(1))
                .all(|right| mostly_shared_sorted(left, right))
        });
        assert_eq!(sets_are_copies_sorted(&refs).matched, all_pairwise);
    }
}

/// Pins both `sets_are_copies` witnesses for future regression visibility:
/// 1. Rotating-core 2,000-row clique (`B \ {b_{i%8}} U {u_i}`, `|B|=8`):
///    every pair shares >= 6/8 = 3/4 (all copies), common core is empty,
///    so `check_all_pairs` executes `2000 * 1999 / 2 = 1,999,000` comparisons.
/// 2. Pigeonhole-reject 2,000-row table: smallest row's rarest prefix hits
///    fewer than `n - 1` other rows -> `false` in `0` comparisons.
#[test]
fn sets_are_copies_rotating_clique_and_pigeonhole_reject_exact_comparisons() {
    let count = 2_000_usize;
    let rotating: Vec<BTreeSet<String>> = (0..count)
        .map(|row| {
            let mut set = BTreeSet::new();
            for base in 0..8_usize {
                if base != row % 8 {
                    let _ = set.insert(format!("b{base}"));
                }
            }
            let _ = set.insert(format!("u{row}"));
            set
        })
        .collect();
    let clique_out = sets_are_copies_indexed(&rotating);
    assert!(clique_out.matched);
    assert_eq!(clique_out.comparisons, count * (count - 1) / 2);

    let reject: Vec<BTreeSet<String>> = (0..count)
        .map(|row| {
            let mut set = BTreeSet::new();
            let _ = set.insert("shared_a".to_owned());
            let _ = set.insert("shared_b".to_owned());
            let _ = set.insert(format!("u_{row}"));
            let _ = set.insert(format!("v_{row}"));
            set
        })
        .collect();
    let reject_out = sets_are_copies_indexed(&reject);
    assert!(!reject_out.matched);
    assert_eq!(reject_out.comparisons, 0);
}

/// Large single-string constant table (8,467 rows) executes 0 comparisons.
#[test]
fn single_string_table_performs_zero_comparisons() {
    let rows: Vec<BTreeSet<&str>> = (0..8_467).map(|_| set_of(&["MaterialIcons"])).collect();
    let outcome = edited_copy_families_indexed(&rows);
    assert_eq!(outcome.families, Vec::<Vec<usize>>::new());
    assert_eq!(outcome.comparisons, 0);
    assert!(!sets_are_copies_indexed(&rows).matched);
    assert!(!some_pair_copied_indexed(&rows).matched);
}

/// 2,000-row 5-string table `{c1, c2, c3, u_i, v_i}` (3 universal strings out
/// of 5 -> 3/5 < 3/4, zero real copies): with per-row `k(5) = 4`, prefix is
/// `{u_i, v_i}`, so universal strings never collide and comparisons == 0!
#[test]
fn five_string_table_with_three_universal_strings_has_zero_comparisons() {
    let count = 2_000_usize;
    let rows: Vec<BTreeSet<String>> = (0..count)
        .map(|index| {
            [
                "c1".to_owned(),
                "c2".to_owned(),
                "c3".to_owned(),
                format!("u_{index}"),
                format!("v_{index}"),
            ]
            .into_iter()
            .collect()
        })
        .collect();
    let outcome = edited_copy_families_indexed(&rows);
    assert_eq!(outcome.families, Vec::<Vec<usize>>::new());
    assert!(
        outcome.comparisons < count,
        "per-row prefix must avoid universal-string collisions, got {}",
        outcome.comparisons
    );
    assert_eq!(outcome.comparisons, 0);
    let any = some_pair_copied_indexed(&rows);
    assert!(!any.matched);
    assert_eq!(any.comparisons, 0);
}

/// Large 4-string data-row table with 2 shared universal strings and 1 planted
/// edited-copy pair executes linear comparisons instead of quadratic.
#[test]
fn four_string_table_with_universal_strings_stays_subquadratic() {
    let count = 2_000_usize;
    let mut rows: Vec<BTreeSet<String>> = (0..count)
        .map(|index| {
            [
                "shared_a".to_owned(),
                "shared_b".to_owned(),
                format!("key_{index}"),
                format!("val_{index}"),
            ]
            .into_iter()
            .collect()
        })
        .collect();
    rows.push(
        [
            "shared_a".to_owned(),
            "shared_b".to_owned(),
            "key_10".to_owned(),
            "val_edited".to_owned(),
        ]
        .into_iter()
        .collect(),
    );
    let outcome = edited_copy_families_indexed(&rows);
    assert_eq!(outcome.families, vec![vec![10, count]]);
    assert!(
        outcome.comparisons < count,
        "expected sub-linear comparisons, got {}",
        outcome.comparisons
    );
}

/// All-copies table of 1,000 rows `{c1, c2, c3, u_i}` completes in O(N)
/// comparisons for both `edited_copy_families_indexed` and `sets_are_copies_indexed`.
#[test]
fn all_copies_clique_stays_linear_via_uniform_root_and_common_core() {
    let count = 1_000_usize;
    let rows: Vec<BTreeSet<String>> = (0..count)
        .map(|index| {
            [
                "c1".to_owned(),
                "c2".to_owned(),
                "c3".to_owned(),
                format!("u_{index}"),
            ]
            .into_iter()
            .collect()
        })
        .collect();
    let outcome = edited_copy_families_indexed(&rows);
    assert_eq!(outcome.families.len(), 1);
    assert_eq!(outcome.families.first().map(Vec::len), Some(count));
    assert!(
        outcome.comparisons <= count.saturating_mul(2),
        "uniform_root should keep clique linear, got {}",
        outcome.comparisons
    );
    let all_copies = sets_are_copies_indexed(&rows);
    assert!(all_copies.matched);
    assert_eq!(all_copies.comparisons, 0);
}

/// A bucket that splits into two families early and merges via a bridge row
/// recovers `uniform_root` so subsequent rows stay O(1) per row.
#[test]
fn joined_late_clique_regains_uniform_root_shortcut() {
    let tail_count = 500_usize;
    let mut rows: Vec<BTreeSet<String>> = vec![
        ["c1", "a1", "a2", "a3"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        ["c1", "b1", "b2", "b3"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        // Bridge merges row 0 and row 1 into one component!
        ["c1", "a1", "a2", "b1", "b2", "b3"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
    ];
    for index in 0..tail_count {
        rows.push(
            [
                "c1".to_owned(),
                "a1".to_owned(),
                "a2".to_owned(),
                format!("t_{index}"),
            ]
            .into_iter()
            .collect(),
        );
    }
    let outcome = edited_copy_families_indexed(&rows);
    assert_eq!(outcome.families.len(), 1);
    assert_eq!(outcome.families.first().map(Vec::len), Some(tail_count + 3));
    assert!(
        outcome.comparisons <= tail_count.saturating_mul(3),
        "recheck_uniform_root must recover O(1) skip after bridge, got {}",
        outcome.comparisons
    );
}

#[test]
fn cross_group_copy_check_ignores_same_group_and_detects_cross_group() {
    let sets = [
        set_of(&["a", "b", "c", "d"]),
        set_of(&["a", "b", "c", "d"]),
        set_of(&["a", "b", "c", "e"]),
    ];
    let refs: Vec<&BTreeSet<&str>> = sets.iter().collect();
    let groups_same = [0_usize, 0, 0];
    let groups_diff = [0_usize, 0, 1];
    assert!(
        !some_pair_copied_across_groups(&refs, |i| groups_same.get(i).copied().unwrap_or(0))
            .matched
    );
    assert!(
        some_pair_copied_across_groups(&refs, |i| groups_diff.get(i).copied().unwrap_or(0)).matched
    );
    assert!(mostly_shared_sorted(
        &["a", "b", "c", "d"],
        &["a", "b", "c", "e"]
    ));
}

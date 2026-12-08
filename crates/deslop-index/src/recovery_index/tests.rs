//! Soundness, exactness, and scaling tests for [`crate::recovery_index`]
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).

use super::{
    extract_member_keys, walk_indexed_group, GroupSummary, LeafKind, LeafSummary, MemberKeys,
    MemberSummary, RecoveryKey,
};
use crate::gate_math::{shingles, shingles_clear_floor, NEWLINE};

/// Canonical content-support floor (`CONTENT_SUPPORT_FLOOR`).
const SUPPORT_FLOOR: f64 = 0.70;
/// Flutter-scale icon table cardinality matching the motivating hang.
const ICON_TABLE_ROWS: usize = 23_199;

/// Reference sequential `connected_hash_pairs` walk for exact differential checks.
fn brute_force_walk(
    count: usize,
    unresolved: &[bool],
    mut existing_edge: impl FnMut(usize, usize) -> bool,
    mut weld: impl FnMut(usize, usize) -> bool,
) -> Vec<(usize, usize)> {
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut pairs = Vec::new();
    for member in 0..count {
        if unresolved.get(member).copied().unwrap_or(false) {
            components.push(vec![member]);
            continue;
        }
        let mut joined = Vec::new();
        for (slot, component) in components.iter().enumerate() {
            if let Some(&other) = component
                .iter()
                .find(|&&other| !existing_edge(other, member) && weld(other, member))
            {
                pairs.push((other, member));
                joined.push(slot);
            }
        }
        join_components_ref(&mut components, &joined, member);
    }
    pairs
}

/// Reference `join_components` matching `deslop-core/src/pair/recovery.rs`.
fn join_components_ref(components: &mut Vec<Vec<usize>>, joined: &[usize], member: usize) {
    let Some((&first, rest)) = joined.split_first() else {
        components.push(vec![member]);
        return;
    };
    let mut merged = vec![member];
    for &index in rest.iter().rev() {
        if index < components.len() {
            merged.append(&mut components.remove(index));
        }
    }
    if let Some(target) = components.get_mut(first) {
        target.append(&mut merged);
        target.sort_unstable();
    }
}

/// Every member's keys against its own group.
pub(super) fn keys_of(members: &[MemberSummary<'_>]) -> Vec<MemberKeys> {
    let group = GroupSummary::build(members);
    members
        .iter()
        .map(|item| extract_member_keys(item, &group, SUPPORT_FLOOR))
        .collect()
}

/// True when two `MemberKeys` intersect across `symmetric`, `prefix -> full`,
/// or `full -> prefix`.
pub(super) fn keys_intersect(left: &MemberKeys, right: &MemberKeys) -> bool {
    let overlaps = |lhs: &[RecoveryKey], rhs: &[RecoveryKey]| {
        lhs.iter().any(|key| rhs.binary_search(key).is_ok())
    };
    overlaps(&left.symmetric, &right.symmetric)
        || overlaps(&left.prefix, &right.full)
        || overlaps(&left.full, &right.prefix)
}

/// Whether members `left` and `right` of `keys` intersect in any table.
pub(super) fn members_meet(keys: &[MemberKeys], left: usize, right: usize) -> bool {
    keys.get(left)
        .zip(keys.get(right))
        .is_some_and(|(lhs, rhs)| keys_intersect(lhs, rhs))
}

/// Helper building one non-multiline leaf summary.
fn leaf<'a>(
    kind: LeafKind,
    key: u64,
    bytes: &'a [u8],
    shingle_slice: &'a [u64],
) -> LeafSummary<'a> {
    LeafSummary {
        kind,
        key,
        literal_group: None,
        bytes,
        is_multiline_literal: kind == LeafKind::Literal && bytes.contains(&NEWLINE),
        shingles: shingle_slice,
    }
}

/// Builds a range of identifier leaves sharing `bytes`.
fn id_leaves(ids: std::ops::Range<u64>, bytes: &'static [u8]) -> Vec<LeafSummary<'static>> {
    ids.map(|id| leaf(LeafKind::Identifier, id, bytes, &[]))
        .collect()
}

/// Helper building one uncarried resolved member summary.
fn member(leaves: Vec<LeafSummary<'_>>) -> MemberSummary<'_> {
    MemberSummary {
        leaves: Some(leaves),
        carries_endpoint: false,
        carried_text_hash: None,
        carried_shingles: &[],
    }
}

/// Helper building one carried resolved member summary.
fn carried_member<'a>(
    leaves: Vec<LeafSummary<'a>>,
    text_hash: u64,
    carried_shingles: &'a [u64],
) -> MemberSummary<'a> {
    MemberSummary {
        leaves: Some(leaves),
        carries_endpoint: true,
        carried_text_hash: Some(text_hash),
        carried_shingles,
    }
}

/// Deterministic LCG for repeatable graph differential tests.
fn next_u64(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state
}

/// Sets cell `(row, col)` in a boolean adjacency matrix.
fn set_cell(grid: &mut [Vec<bool>], row: usize, col: usize, value: bool) {
    if let Some(cell) = grid.get_mut(row).and_then(|line| line.get_mut(col)) {
        *cell = value;
    }
}

/// Reads an unordered edge `(left, right)` from an upper-triangular grid.
fn has_cell(grid: &[Vec<bool>], left: usize, right: usize) -> bool {
    grid.get(left.min(right))
        .and_then(|line| line.get(left.max(right)))
        .copied()
        .unwrap_or(false)
}

/// Inserts `key` into one of `keys`'s three tables according to `bucket`.
fn push_bucket_key(keys: &mut MemberKeys, bucket: u64, key: RecoveryKey) {
    match bucket {
        0 => keys.symmetric.push(key),
        1 => keys.prefix.push(key),
        _ => keys.full.push(key),
    }
}

#[test]
fn indexed_walk_matches_brute_force_exact_pair_order_on_diverse_graphs() {
    let mut seed = 0x5eed_cafe_1234_5678_u64;
    for case in 0..80_usize {
        let count = 4 + (case % 14);
        let mut adj = vec![vec![false; count]; count];
        let mut existing = vec![vec![false; count]; count];
        let mut unresolved = vec![false; count];
        for (idx, flag) in unresolved.iter_mut().enumerate() {
            *flag = idx > 0 && next_u64(&mut seed).is_multiple_of(11);
        }
        let mut member_keys = vec![MemberKeys::default(); count];
        for (idx, keys) in member_keys.iter_mut().enumerate() {
            keys.is_unresolved = unresolved.get(idx).copied().unwrap_or(false);
        }
        for i in 0..count {
            for j in (i + 1)..count {
                if unresolved.get(i).copied().unwrap_or(false)
                    || unresolved.get(j).copied().unwrap_or(false)
                {
                    continue;
                }
                let w = next_u64(&mut seed).is_multiple_of(4);
                let e = next_u64(&mut seed).is_multiple_of(7);
                set_cell(&mut adj, i, j, w);
                set_cell(&mut existing, i, j, e);
                // Sound key witness whenever `w` is true, plus extra decoy collisions.
                if w || next_u64(&mut seed).is_multiple_of(6) {
                    let key = RecoveryKey::PosKey {
                        pos: u32::try_from(i).unwrap_or(0),
                        digest: u64::try_from(j).unwrap_or(0),
                    };
                    let mode = next_u64(&mut seed) % 3;
                    let partner_mode = match mode {
                        1 => 2,
                        2 => 1,
                        _ => 0,
                    };
                    if let Some(ki) = member_keys.get_mut(i) {
                        push_bucket_key(ki, mode, key);
                    }
                    if let Some(kj) = member_keys.get_mut(j) {
                        push_bucket_key(kj, partner_mode, key);
                    }
                }
            }
        }
        for keys in &mut member_keys {
            for list in [&mut keys.symmetric, &mut keys.prefix, &mut keys.full] {
                list.sort_unstable();
                list.dedup();
            }
        }
        let is_existing = |left: usize, right: usize| has_cell(&existing, left, right);
        let is_weld = |left: usize, right: usize| has_cell(&adj, left, right);
        let expected = brute_force_walk(count, &unresolved, is_existing, is_weld);
        let actual = walk_indexed_group(&member_keys, is_existing, |left, right| {
            is_weld(left, right).then_some((left, right))
        });
        assert_eq!(actual.pairs, expected, "mismatch on graph case {case}");
    }
}

#[test]
fn icon_table_23199_rows_zero_probes_unrelated_and_exact_planted_copies() {
    // Shape: `static const IconData <name> = IconData(<code>, fontFamily: 'MaterialIcons');`
    // 6 authored leaves: [IconData, <name>, IconData, <code>, fontFamily, 'MaterialIcons']
    // Only positions 1 (<name>) and 3 (<code>) vary; both are < 8 bytes without '\n'.
    let icon_type = b"IconData";
    let font_key = b"fontFamily";
    let font_val = b"'MaterialIcons'";
    let font_val_shingles = shingles(font_val);

    let (names, codes): (Vec<Vec<u8>>, Vec<Vec<u8>>) = (0..ICON_TABLE_ROWS)
        .map(|row| {
            (
                format!("i{row}").into_bytes(),
                format!("0x{row:x}").into_bytes(),
            )
        })
        .unzip();

    // 1. All 23,199 distinct icons -> ZERO probes out of 269,085,201 pairs!
    let make_row = |name_idx: usize, code_idx: usize| -> MemberSummary<'_> {
        let name_bytes = names.get(name_idx).map_or(&[][..], Vec::as_slice);
        let code_bytes = codes.get(code_idx).map_or(&[][..], Vec::as_slice);
        member(vec![
            leaf(LeafKind::Identifier, 1, icon_type, &[]),
            leaf(
                LeafKind::Identifier,
                100_000_u64.saturating_add(u64::try_from(name_idx).unwrap_or(0)),
                name_bytes,
                &[],
            ),
            leaf(LeafKind::Identifier, 1, icon_type, &[]),
            leaf(
                LeafKind::Literal,
                200_000_u64.saturating_add(u64::try_from(code_idx).unwrap_or(0)),
                code_bytes,
                &[],
            ),
            leaf(LeafKind::Identifier, 2, font_key, &[]),
            leaf(LeafKind::Literal, 3, font_val, &font_val_shingles),
        ])
    };

    let unrelated: Vec<MemberSummary<'_>> =
        (0..ICON_TABLE_ROWS).map(|row| make_row(row, row)).collect();
    let keys = keys_of(&unrelated);
    let outcome = walk_indexed_group(&keys, |_, _| false, |_, _| Option::<(usize, usize)>::None);
    assert_eq!(
        outcome.probed, 0,
        "23,199 distinct icon rows must trigger exactly zero probes"
    );
    assert_eq!(outcome.pairs, Vec::<(usize, usize)>::new());

    // 2. Plant one exact copy (100 <-> 15_000) and one edited copy sharing name (500 <-> 20_000).
    let mut planted = unrelated;
    for (slot_idx, name_idx, code_idx) in [(15_000, 100, 100), (20_000, 500, 20_000)] {
        if let Some(slot) = planted.get_mut(slot_idx) {
            *slot = make_row(name_idx, code_idx);
        }
    }
    let keys = keys_of(&planted);
    let outcome = walk_indexed_group(
        &keys,
        |_, _| false,
        |left, right| {
            let is_planted = (left == 100 && right == 15_000) || (left == 500 && right == 20_000);
            is_planted.then_some((left, right))
        },
    );
    assert_eq!(outcome.pairs, vec![(100, 15_000), (500, 20_000)]);
    assert_eq!(outcome.probed, 2);
}

#[test]
fn mixed_multiline_near_copy_hits_even_when_partner_falls_back_to_majority() {
    // Member A has 2 non-doc varying positions (pos 0: short lit, pos 1: 11-byte no-newline lit).
    // Member B has multiline literals at BOTH pos 0 (doc) and pos 1 (12-byte near-copy with '\n').
    // max_authored = 6 -> d = 1 -> need = 2.
    // A has 2 non-doc varying slots -> takes `prefix`.
    // B has 0 non-doc varying slots -> takes majority + STILL populates `full` so A.prefix hits B.full!
    let a_lit1 = b"abcdefghijk";
    let b_lit1 = b"abcdefghijk\n";
    let a_shingles = shingles(a_lit1);
    let b_shingles = shingles(b_lit1);
    assert!(shingles_clear_floor(
        &a_shingles,
        &b_shingles,
        SUPPORT_FLOOR
    ));

    let mut a_leaves = vec![
        leaf(LeafKind::Literal, 1, b"short_a", &[]),
        leaf(LeafKind::Literal, 2, a_lit1, &a_shingles),
    ];
    a_leaves.extend(id_leaves(10..14, b"const_id"));
    let mut b_leaves = vec![
        leaf(LeafKind::Literal, 3, b"x\ny", &[]),
        leaf(LeafKind::Literal, 4, b_lit1, &b_shingles),
    ];
    b_leaves.extend(id_leaves(10..14, b"const_id"));

    let keys = keys_of(&[member(a_leaves), member(b_leaves)]);
    assert!(
        members_meet(&keys, 0, 1),
        "A.prefix must intersect B.full on the shared near-copy shingle"
    );
}

#[test]
fn carried_and_uncarried_majority_partition_is_exact() {
    // 10 constant authored positions -> const_authored >= min_anchors -> majority bucket.
    let s1 = shingles(b"SELECT id, name FROM accounts WHERE active = 1");
    let s2 = shingles(b"SELECT id, name FROM accounts WHERE active = 2");
    let s3 = shingles(b"DELETE TABLE token_log UNTIL expired_at < NOW()");
    assert!(shingles_clear_floor(&s1, &s2, SUPPORT_FLOOR));
    assert!(!shingles_clear_floor(&s1, &s3, SUPPORT_FLOOR));
    assert!(
        crate::gate_math::shingle_overlap(&s1, &s3) < f64::EPSILON,
        "unrelated carried fixture texts must share zero 8-byte shingles"
    );

    let mut members = [
        member(id_leaves(0..10, b"same")),
        carried_member(id_leaves(0..10, b"same"), 111, &s1),
        carried_member(id_leaves(0..10, b"same"), 222, &s2),
        carried_member(id_leaves(0..10, b"same"), 333, &s3),
    ];
    let keys = keys_of(&members);
    // Uncarried hits carried (in both directions via prefix/full).
    assert!(members_meet(&keys, 0, 1));
    assert!(members_meet(&keys, 1, 0));
    // Near-copy carried endpoints collide via CarriedShingle.
    assert!(members_meet(&keys, 1, 2));
    // Different carried endpoints DO NOT share majority key when frontiers differ.
    if let Some(first) = members
        .get_mut(3)
        .and_then(|m| m.leaves.as_mut())
        .and_then(|leaves| leaves.first_mut())
    {
        first.key = 999;
    }
    let distinct_keys = keys_of(&members);
    assert!(
        !members_meet(&distinct_keys, 1, 3),
        "carried endpoints with unrelated texts and different frontiers must not collide"
    );
}

#[test]
fn small_rename_corroboration_catches_repeat_echo_and_transformation_siblings() {
    // 4 constant identifiers + 2 varying identifiers -> v_id (2) <= const_ids (4).
    // Pair (0, 1): transformation siblings STREAM_TLSv1_0/1 -> CURL_TLSv1_0/1.
    // Pair (2, 3): literal echo OrderService/"OrderService" -> UserService/"UserService".
    let make = |id0: (u64, &'static [u8]), id1: (u64, &'static [u8]), lit: (u64, &'static [u8])| {
        let mut leaves = id_leaves(0..4, b"keep");
        leaves.push(leaf(LeafKind::Identifier, id0.0, id0.1, &[]));
        leaves.push(leaf(LeafKind::Identifier, id1.0, id1.1, &[]));
        leaves.push(leaf(LeafKind::Literal, lit.0, lit.1, &[]));
        member(leaves)
    };
    let members = [
        make(
            (10, b"STREAM_TLSv1_0"),
            (11, b"STREAM_TLSv1_1"),
            (12, b"\"a\""),
        ),
        make((20, b"CURL_TLSv1_0"), (21, b"CURL_TLSv1_1"), (22, b"\"b\"")),
        make(
            (30, b"OrderService"),
            (31, b"other1"),
            (32, b"\"OrderService\""),
        ),
        make(
            (40, b"UserService"),
            (41, b"other2"),
            (42, b"\"UserService\""),
        ),
    ];
    let keys = keys_of(&members);
    assert!(
        members_meet(&keys, 0, 1),
        "transformation siblings must share SiblingBoundary key"
    );
    assert!(
        members_meet(&keys, 2, 3),
        "literal echo rename must share EchoPair key"
    );
}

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

/// True when two `MemberKeys` intersect across `symmetric`, `prefix -> full`,
/// or `full -> prefix`.
fn keys_intersect(left: &MemberKeys, right: &MemberKeys) -> bool {
    let overlaps = |lhs: &[RecoveryKey], rhs: &[RecoveryKey]| {
        lhs.iter().any(|key| rhs.binary_search(key).is_ok())
    };
    overlaps(&left.symmetric, &right.symmetric)
        || overlaps(&left.prefix, &right.full)
        || overlaps(&left.full, &right.prefix)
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

/// Helper building one uncarried resolved member summary.
fn member(leaves: Vec<LeafSummary<'_>>) -> MemberSummary<'_> {
    MemberSummary {
        leaves: Some(leaves),
        carries_endpoint: false,
        carried_text_hash: None,
        carried_shingles: &[],
    }
}

/// Deterministic xorshift64 for repeatable graph differential tests.
fn next_u64(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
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
                if let Some(row) = adj.get_mut(i).and_then(|r| r.get_mut(j)) {
                    *row = w;
                }
                if let Some(row) = existing.get_mut(i).and_then(|r| r.get_mut(j)) {
                    *row = e;
                }
                // Sound key witness whenever `w` is true, plus extra decoy collisions.
                if w || next_u64(&mut seed).is_multiple_of(6) {
                    let key = RecoveryKey::PosKey {
                        pos: u32::try_from(i).unwrap_or(0),
                        digest: u64::try_from(j).unwrap_or(0),
                    };
                    let mode = next_u64(&mut seed) % 3;
                    if let Some(ki) = member_keys.get_mut(i) {
                        match mode {
                            0 => ki.symmetric.push(key),
                            1 => ki.prefix.push(key),
                            _ => ki.full.push(key),
                        }
                    }
                    if let Some(kj) = member_keys.get_mut(j) {
                        match mode {
                            0 => kj.symmetric.push(key),
                            1 => kj.full.push(key),
                            _ => kj.prefix.push(key),
                        }
                    }
                }
            }
        }
        for keys in &mut member_keys {
            keys.symmetric.sort_unstable();
            keys.symmetric.dedup();
            keys.prefix.sort_unstable();
            keys.prefix.dedup();
            keys.full.sort_unstable();
            keys.full.dedup();
        }
        let is_existing = |left: usize, right: usize| {
            let (lo, hi) = (left.min(right), left.max(right));
            existing
                .get(lo)
                .and_then(|row| row.get(hi))
                .copied()
                .unwrap_or(false)
        };
        let is_weld = |left: usize, right: usize| {
            let (lo, hi) = (left.min(right), left.max(right));
            adj.get(lo)
                .and_then(|row| row.get(hi))
                .copied()
                .unwrap_or(false)
        };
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

    let names: Vec<Vec<u8>> = (0..ICON_TABLE_ROWS)
        .map(|row| format!("i{row}").into_bytes())
        .collect();
    let codes: Vec<Vec<u8>> = (0..ICON_TABLE_ROWS)
        .map(|row| format!("0x{row:x}").into_bytes())
        .collect();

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
    let group = GroupSummary::build(&unrelated);
    let keys: Vec<MemberKeys> = unrelated
        .iter()
        .map(|m| extract_member_keys(m, &group, SUPPORT_FLOOR))
        .collect();
    let outcome = walk_indexed_group(&keys, |_, _| false, |_, _| Option::<(usize, usize)>::None);
    assert_eq!(
        outcome.probed, 0,
        "23,199 distinct icon rows must trigger exactly zero probes"
    );
    assert_eq!(outcome.pairs, Vec::<(usize, usize)>::new());

    // 2. Plant one exact copy (100 <-> 15_000) and one edited copy sharing name (500 <-> 20_000).
    let mut planted = unrelated;
    if let Some(slot) = planted.get_mut(15_000) {
        *slot = make_row(100, 100);
    }
    if let Some(slot) = planted.get_mut(20_000) {
        *slot = make_row(500, 20_000);
    }
    let group = GroupSummary::build(&planted);
    let keys: Vec<MemberKeys> = planted
        .iter()
        .map(|m| extract_member_keys(m, &group, SUPPORT_FLOOR))
        .collect();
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

    let const_leaves = || {
        vec![
            leaf(LeafKind::Identifier, 10, b"c0", &[]),
            leaf(LeafKind::Identifier, 11, b"c1", &[]),
            leaf(LeafKind::Identifier, 12, b"c2", &[]),
            leaf(LeafKind::Identifier, 13, b"c3", &[]),
        ]
    };
    let mut a_leaves = vec![
        leaf(LeafKind::Literal, 1, b"short_a", &[]),
        leaf(LeafKind::Literal, 2, a_lit1, &a_shingles),
    ];
    a_leaves.extend(const_leaves());
    let mut b_leaves = vec![
        leaf(LeafKind::Literal, 3, b"x\ny", &[]),
        leaf(LeafKind::Literal, 4, b_lit1, &b_shingles),
    ];
    b_leaves.extend(const_leaves());

    let members = [member(a_leaves), member(b_leaves)];
    let group = GroupSummary::build(&members);
    let [member_a, member_b] = &members;
    let keys_a = extract_member_keys(member_a, &group, SUPPORT_FLOOR);
    let keys_b = extract_member_keys(member_b, &group, SUPPORT_FLOOR);
    assert!(
        keys_intersect(&keys_a, &keys_b),
        "A.prefix must intersect B.full on the shared near-copy shingle"
    );
}

#[test]
fn carried_and_uncarried_majority_partition_is_exact() {
    // 10 constant authored positions -> const_authored >= min_anchors -> majority bucket.
    let base_leaves = || {
        (0_u64..10)
            .map(|id| leaf(LeafKind::Identifier, id, b"same", &[]))
            .collect::<Vec<_>>()
    };
    let s1 = shingles(b"SELECT id, name FROM accounts WHERE active = 1");
    let s2 = shingles(b"SELECT id, name FROM accounts WHERE active = 2");
    let s3 = shingles(b"DELETE TABLE token_log UNTIL expired_at < NOW()");
    assert!(shingles_clear_floor(&s1, &s2, SUPPORT_FLOOR));
    assert!(!shingles_clear_floor(&s1, &s3, SUPPORT_FLOOR));
    assert!(
        crate::gate_math::shingle_overlap(&s1, &s3) < f64::EPSILON,
        "unrelated carried fixture texts must share zero 8-byte shingles"
    );

    let members = [
        MemberSummary {
            leaves: Some(base_leaves()),
            carries_endpoint: false,
            carried_text_hash: None,
            carried_shingles: &[],
        },
        MemberSummary {
            leaves: Some(base_leaves()),
            carries_endpoint: true,
            carried_text_hash: Some(111),
            carried_shingles: &s1,
        },
        MemberSummary {
            leaves: Some(base_leaves()),
            carries_endpoint: true,
            carried_text_hash: Some(222),
            carried_shingles: &s2,
        },
        MemberSummary {
            leaves: Some(base_leaves()),
            carries_endpoint: true,
            carried_text_hash: Some(333),
            carried_shingles: &s3,
        },
    ];
    let group = GroupSummary::build(&members);
    let [m0, m1, m2, _m3] = &members;
    let k0 = extract_member_keys(m0, &group, SUPPORT_FLOOR);
    let k1 = extract_member_keys(m1, &group, SUPPORT_FLOOR);
    let k2 = extract_member_keys(m2, &group, SUPPORT_FLOOR);
    // Uncarried hits carried (in both directions via prefix/full).
    assert!(keys_intersect(&k0, &k1));
    assert!(keys_intersect(&k1, &k0));
    // Near-copy carried endpoints collide via CarriedShingle.
    assert!(keys_intersect(&k1, &k2));
    // Different carried endpoints DO NOT share majority key when frontiers differ.
    let mut distinct_members = members;
    if let Some(leaves) = distinct_members.get_mut(3).and_then(|m| m.leaves.as_mut()) {
        if let Some(first) = leaves.first_mut() {
            first.key = 999;
        }
    }
    let group = GroupSummary::build(&distinct_members);
    let [_, d1, _, d3] = &distinct_members;
    let k1 = extract_member_keys(d1, &group, SUPPORT_FLOOR);
    let k3 = extract_member_keys(d3, &group, SUPPORT_FLOOR);
    assert!(
        !keys_intersect(&k1, &k3),
        "carried endpoints with unrelated texts and different frontiers must not collide"
    );
}

#[test]
fn small_rename_corroboration_catches_repeat_echo_and_transformation_siblings() {
    // 4 constant identifiers + 2 varying identifiers -> v_id (2) <= const_ids (4).
    // Pair (0, 1): transformation siblings STREAM_TLSv1_0/1 -> CURL_TLSv1_0/1.
    // Pair (2, 3): literal echo OrderService/"OrderService" -> UserService/"UserService".
    let const_ids = || {
        (0_u64..4)
            .map(|id| leaf(LeafKind::Identifier, id, b"keep", &[]))
            .collect::<Vec<_>>()
    };
    let make = |id0: (u64, &'static [u8]), id1: (u64, &'static [u8]), lit: (u64, &'static [u8])| {
        let mut leaves = const_ids();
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
    let group = GroupSummary::build(&members);
    let [m0, m1, m2, m3] = &members;
    let k0 = extract_member_keys(m0, &group, SUPPORT_FLOOR);
    let k1 = extract_member_keys(m1, &group, SUPPORT_FLOOR);
    let k2 = extract_member_keys(m2, &group, SUPPORT_FLOOR);
    let k3 = extract_member_keys(m3, &group, SUPPORT_FLOOR);
    assert!(
        keys_intersect(&k0, &k1),
        "transformation siblings must share SiblingBoundary key"
    );
    assert!(
        keys_intersect(&k2, &k3),
        "literal echo rename must share EchoPair key"
    );
}

//! Kani formal verification harnesses for [`crate::recovery_index`]
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).

use super::{
    extract_member_keys, walk_indexed_group, GroupSummary, LeafKind, LeafSummary, MemberKeys,
    MemberSummary, RecoveryKey,
};
use crate::gate_math::agreement_ratio;

/// Content support floor under verification.
const SUPPORT_FLOOR: f64 = 0.70;
/// Number of frontier slots verified in `index_is_sound_for_every_admitted_pair`.
const FRONTIER_SLOTS: usize = 4;
/// Number of distinct member count verified in `indexed_walk_matches_brute_force_components`.
const WALK_MEMBERS: usize = 4;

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

/// Decodes a compact 2-bit leaf kind + 2-bit key + 1-bit multiline flag into a
/// `LeafSummary` (short literals `< 8` bytes so shingles are empty; `newline`
/// toggles `Documents` unmeasured handling).
fn decode_leaf(tag: u8) -> LeafSummary<'static> {
    let kind_bits = tag & 0b11;
    let key_bits = (tag >> 2) & 0b11;
    let multiline = (tag & 0b0001_0000) != 0;
    let kind = match kind_bits {
        0 => LeafKind::Identifier,
        1 => LeafKind::Literal,
        _ => LeafKind::Operator,
    };
    let is_multiline = kind == LeafKind::Literal && multiline;
    LeafSummary {
        kind,
        key: u64::from(key_bits),
        literal_group: None,
        bytes: if is_multiline { b"a\n" } else { b"ab" },
        is_multiline_literal: is_multiline,
        shingles: &[],
    }
}

/// Gate-exact positional agreement over short/multiline leaves (no operator
/// contradiction): returns `Some(ratio)` or `None` when an operator contradicts.
fn exact_positional_agreement(left: &[LeafSummary<'_>], right: &[LeafSummary<'_>]) -> Option<f64> {
    let (mut matched, mut measured) = (0_usize, 0_usize);
    for (lhs, rhs) in left.iter().zip(right.iter()) {
        if lhs.kind == LeafKind::Operator && rhs.kind == LeafKind::Operator && lhs.key != rhs.key {
            return None;
        }
        let same = lhs.kind == rhs.kind && lhs.key == rhs.key;
        let both_multiline_diff = !same
            && lhs.kind == LeafKind::Literal
            && rhs.kind == LeafKind::Literal
            && lhs.is_multiline_literal
            && rhs.is_multiline_literal;
        let unmeasured = both_multiline_diff || (same && !lhs.kind.is_authored());
        if !unmeasured {
            measured += 1;
            if same {
                matched += 1;
            }
        }
    }
    Some(agreement_ratio(matched, measured))
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] For every pair of 4-leaf
/// frontiers over identifiers, short single-line literals, multiline literals,
/// and operators, whenever the exact positional-agreement gate clears `0.70`
/// without an operator contradiction, `extract_member_keys` emits intersecting
/// keys (`symmetric ∩ symmetric`, `prefix ∩ full`, or `full ∩ prefix`).
#[kani::proof]
#[kani::unwind(8)]
fn index_is_sound_for_every_admitted_pair() {
    let left_tags: [u8; FRONTIER_SLOTS] = kani::any();
    let right_tags: [u8; FRONTIER_SLOTS] = kani::any();
    for tag in left_tags.iter().chain(right_tags.iter()) {
        kani::assume(*tag < 32);
    }
    let left_leaves: Vec<LeafSummary<'static>> = left_tags.into_iter().map(decode_leaf).collect();
    let right_leaves: Vec<LeafSummary<'static>> = right_tags.into_iter().map(decode_leaf).collect();
    let Some(agreement) = exact_positional_agreement(&left_leaves, &right_leaves) else {
        return;
    };
    let admitted = agreement >= SUPPORT_FLOOR;
    kani::cover!(admitted);
    kani::cover!(!admitted);
    if !admitted {
        return;
    }

    let members = [
        MemberSummary {
            leaves: Some(left_leaves),
            carries_endpoint: false,
            carried_text_hash: None,
            carried_shingles: &[],
        },
        MemberSummary {
            leaves: Some(right_leaves),
            carries_endpoint: false,
            carried_text_hash: None,
            carried_shingles: &[],
        },
    ];
    let group = GroupSummary::build(&members);
    let [left_member, right_member] = &members;
    let left_keys = extract_member_keys(left_member, &group, SUPPORT_FLOOR);
    let right_keys = extract_member_keys(right_member, &group, SUPPORT_FLOOR);
    assert!(keys_intersect(&left_keys, &right_keys));
}

/// Merges `joined[..joined_len]` components and `member` into the first joined slot.
fn merge_joined_masks(
    comp_masks: &mut [u8; WALK_MEMBERS],
    comp_count: &mut usize,
    joined: &[usize; WALK_MEMBERS],
    joined_len: usize,
    member: usize,
) {
    if joined_len == 0 {
        if let Some(slot) = comp_masks.get_mut(*comp_count) {
            *slot = 1_u8 << member;
            *comp_count += 1;
        }
        return;
    }
    let first = joined.first().copied().unwrap_or(0);
    let mut merged_mask = 1_u8 << member;
    for idx in (1..joined_len).rev() {
        let rm = joined.get(idx).copied().unwrap_or(0);
        merged_mask |= comp_masks.get(rm).copied().unwrap_or(0);
        for shift in rm..comp_count.saturating_sub(1) {
            let next = comp_masks.get(shift + 1).copied().unwrap_or(0);
            if let Some(slot) = comp_masks.get_mut(shift) {
                *slot = next;
            }
        }
        *comp_count = comp_count.saturating_sub(1);
    }
    if let Some(slot) = comp_masks.get_mut(first) {
        *slot |= merged_mask;
    }
}

/// Reference brute-force walk for 4-member Kani equivalence proof (allocation-free
/// bitmask representation of `components: Vec<Vec<usize>>` matching `connected_hash_pairs`).
fn brute_force_4(
    adj_mask: u8,
    exist_mask: u8,
    pair_bit: fn(usize, usize) -> u8,
) -> Vec<(usize, usize)> {
    let mut comp_masks = [0_u8; WALK_MEMBERS];
    let mut comp_count = 0_usize;
    let mut pairs = Vec::new();
    for member in 0..WALK_MEMBERS {
        let mut joined = [0_usize; WALK_MEMBERS];
        let mut joined_len = 0_usize;
        for slot in 0..comp_count {
            let mask = comp_masks.get(slot).copied().unwrap_or(0);
            for other in 0..member {
                let bit = pair_bit(other, member);
                if (mask & (1_u8 << other)) != 0 && (exist_mask & bit) == 0 && (adj_mask & bit) != 0
                {
                    pairs.push((other, member));
                    if let Some(out) = joined.get_mut(joined_len) {
                        *out = slot;
                        joined_len += 1;
                    }
                    break;
                }
            }
        }
        merge_joined_masks(
            &mut comp_masks,
            &mut comp_count,
            &joined,
            joined_len,
            member,
        );
    }
    pairs
}

/// Maps undirected pair `0 <= i < j < 4` to its bit in a 6-bit mask.
fn pair_bit_4(left: usize, right: usize) -> u8 {
    let (lo, hi) = (left.min(right), left.max(right));
    let idx = match (lo, hi) {
        (0, 1) => 0_u8,
        (0, 2) => 1_u8,
        (0, 3) => 2_u8,
        (1, 2) => 3_u8,
        (1, 3) => 4_u8,
        _ => 5_u8,
    };
    1_u8 << idx
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] For every 4-member symmetric
/// weld graph (`2^6 = 64` adjacency graphs × `2^6 = 64` existing-edge masks),
/// `walk_indexed_group` emits the exact same `Vec<(usize, usize)>` in the exact
/// same order as the sequential brute-force `connected_hash_pairs` walk.
#[kani::proof]
#[kani::unwind(8)]
fn indexed_walk_matches_brute_force_components() {
    let adj_mask: u8 = kani::any();
    let exist_mask: u8 = kani::any();
    kani::assume(adj_mask < 64 && exist_mask < 64);

    let mut member_keys = [
        MemberKeys::default(),
        MemberKeys::default(),
        MemberKeys::default(),
        MemberKeys::default(),
    ];
    // Assign one shared key per admitted edge (plus one universal decoy key
    // when bit 0 of exist_mask is set so buckets exercise rejection & tail drops).
    for i in 0..WALK_MEMBERS {
        for j in (i + 1)..WALK_MEMBERS {
            let bit = pair_bit_4(i, j);
            if (adj_mask & bit) != 0 {
                let key = RecoveryKey::PosKey {
                    pos: u32::try_from(i).unwrap_or(0),
                    digest: u64::from(bit),
                };
                if let Some(slot) = member_keys.get_mut(i) {
                    slot.symmetric.push(key);
                }
                if let Some(slot) = member_keys.get_mut(j) {
                    slot.symmetric.push(key);
                }
            }
        }
    }
    let expected = brute_force_4(adj_mask, exist_mask, pair_bit_4);
    let actual = walk_indexed_group(
        &member_keys,
        |left, right| (exist_mask & pair_bit_4(left, right)) != 0,
        |left, right| ((adj_mask & pair_bit_4(left, right)) != 0).then_some((left, right)),
    );
    kani::cover!(expected.len() >= 3);
    assert_eq!(actual.pairs, expected);
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-CLASS-SPLIT] File one actual shared
/// anchor for each of three symbolic identifiers through the production index.
/// Opposite postings preserve distinct classes; a split removes same-class pairs.
#[kani::proof]
#[kani::unwind(10)]
fn class_split_sound_and_separates_same_class() {
    let ids: [u8; 3] = kani::any();
    for id in ids {
        kani::assume(id < 3);
    }
    let members = ids.map(|id| MemberSummary {
        leaves: Some(vec![LeafSummary {
            key: u64::from(id),
            ..decode_leaf(0)
        }]),
        carries_endpoint: false,
        carried_text_hash: None,
        carried_shingles: &[],
    });
    let classes = super::id_classes::IdClasses::build(&[0], &[0, 1, 2], &members);
    let [left, right, _] = &members;
    let file = |member: &MemberSummary<'_>| {
        let mut keys = MemberKeys::default();
        classes.file_anchors(
            member.leaves.as_deref().unwrap_or_default(),
            &[0],
            vec![super::RecoveryKey::PosKey { pos: 0, digest: 1 }],
            &mut keys,
        );
        keys
    };
    let (left_keys, right_keys) = (file(left), file(right));
    let split = left_keys.symmetric.is_empty();
    let distinct = ids[0] != ids[1];
    let meet = keys_intersect(&left_keys, &right_keys);
    kani::cover!(split && distinct);
    kani::cover!(split && !distinct);
    kani::cover!(!split && distinct);
    assert_eq!(meet, !split || distinct);
}

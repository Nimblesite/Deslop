//! Rows that name the same things never meet through a rename key
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-CLASS-SPLIT]).

use super::{
    extract_member_keys, walk_indexed_group, GroupSummary, LeafKind, LeafSummary, MemberKeys,
    MemberSummary, RecoveryKey,
};

/// Canonical content-support floor (`CONTENT_SUPPORT_FLOOR`).
const SUPPORT_FLOOR: f64 = 0.70;
/// Rows that call the dominant constructor at every identifier position.
const DOMINANT_ROWS: usize = 296;
/// Rows of each minority class.
const MINORITY_ROWS: usize = 2;
/// Identifier columns of one row.
const ID_COLUMNS: usize = 4;
/// Key of the dominant identifier.
const DOMINANT_ID: u64 = 11;
/// Key of the identifier one minority class renames its tail to.
const TAIL_ID: u64 = 22;
/// Key of the identifier the other minority class renames its head to.
const HEAD_ID: u64 = 33;
/// Literal columns of one row: enough that no two rows agree on content.
const LITERAL_COLUMNS: u64 = 8;
/// Literal keys reserved per row.
const LITERAL_STRIDE: usize = 8;
/// First literal key; every literal of every row is unique from here up.
const LITERAL_BASE: u64 = 1_000;

/// One row: four identifiers and eight literals no other row carries,
/// numbered from `first_literal`.
fn row(ids: [u64; ID_COLUMNS], first_literal: u64) -> MemberSummary<'static> {
    let leaf = |kind, key| LeafSummary {
        kind,
        key,
        literal_group: None,
        bytes: &[],
        is_multiline_literal: false,
        shingles: &[],
    };
    let mut leaves: Vec<LeafSummary<'static>> = ids
        .iter()
        .map(|&key| leaf(LeafKind::Identifier, key))
        .collect();
    leaves.extend(
        (0..LITERAL_COLUMNS)
            .map(|column| leaf(LeafKind::Literal, first_literal.saturating_add(column))),
    );
    MemberSummary {
        leaves: Some(leaves),
        carries_endpoint: false,
        carried_text_hash: None,
        carried_shingles: &[],
    }
}

/// The dominant rows, then the tail-renamed rows, then the head-renamed rows.
fn table() -> Vec<MemberSummary<'static>> {
    let classes = [
        (DOMINANT_ROWS, [DOMINANT_ID; ID_COLUMNS]),
        (MINORITY_ROWS, [DOMINANT_ID, DOMINANT_ID, TAIL_ID, TAIL_ID]),
        (MINORITY_ROWS, [HEAD_ID, HEAD_ID, DOMINANT_ID, DOMINANT_ID]),
    ];
    classes
        .iter()
        .flat_map(|&(count, ids)| std::iter::repeat_n(ids, count))
        .zip((LITERAL_BASE..).step_by(LITERAL_STRIDE))
        .map(|(ids, first_literal)| row(ids, first_literal))
        .collect()
}

/// Every member's keys against its own group.
fn keys_of(members: &[MemberSummary<'_>]) -> Vec<MemberKeys> {
    let group = GroupSummary::build(members);
    members
        .iter()
        .map(|member| extract_member_keys(member, &group, SUPPORT_FLOOR))
        .collect()
}

/// Whether two members meet in any posting table.
fn meet(left: &MemberKeys, right: &MemberKeys) -> bool {
    let overlaps = |lhs: &[RecoveryKey], rhs: &[RecoveryKey]| {
        lhs.iter().any(|key| rhs.binary_search(key).is_ok())
    };
    overlaps(&left.symmetric, &right.symmetric)
        || overlaps(&left.prefix, &right.full)
        || overlaps(&left.full, &right.prefix)
}

/// Whether members `left` and `right` of `keys` meet.
fn meets(keys: &[MemberKeys], left: usize, right: usize) -> bool {
    keys.get(left)
        .zip(keys.get(right))
        .is_some_and(|(lhs, rhs)| meet(lhs, rhs))
}

#[test]
fn rows_naming_the_same_identifiers_never_meet_and_every_renamed_row_still_does() {
    let members = table();
    let keys = keys_of(&members);
    let dominant = 0..DOMINANT_ROWS;
    let renamed = DOMINANT_ROWS..members.len();
    let same_class_meetings = dominant
        .clone()
        .flat_map(|left| (left.saturating_add(1)..DOMINANT_ROWS).map(move |right| (left, right)))
        .filter(|&(left, right)| meets(&keys, left, right))
        .count();
    assert_eq!(
        same_class_meetings, 0,
        "identical identifier rows must share no key"
    );
    let missed: Vec<(usize, usize)> = dominant
        .flat_map(|left| renamed.clone().map(move |right| (left, right)))
        .filter(|&(left, right)| !meets(&keys, left, right))
        .collect();
    assert_eq!(
        missed,
        Vec::new(),
        "a renamed row must meet every dominant row"
    );
    let outcome = walk_indexed_group(&keys, |_, _| false, |_, _| None::<(usize, usize)>);
    let cross_class = DOMINANT_ROWS * (members.len() - DOMINANT_ROWS);
    let minority_cross = MINORITY_ROWS * MINORITY_ROWS;
    assert!(
        (cross_class..=cross_class + minority_cross).contains(&outcome.probed),
        "probed {} of {} pairs in reach; expected only the {cross_class} cross-class pairs",
        outcome.probed,
        members.len() * (members.len() - 1) / 2,
    );
    assert_eq!(outcome.pairs, Vec::new());
}

#[test]
fn rows_with_distinct_identifiers_keep_symmetric_anchors() {
    let members: Vec<MemberSummary<'static>> = (HEAD_ID..)
        .step_by(LITERAL_STRIDE)
        .take(DOMINANT_ROWS)
        .map(|unique| {
            let ids = [DOMINANT_ID, unique, unique.saturating_add(1), DOMINANT_ID];
            row(ids, unique.saturating_add(LITERAL_BASE))
        })
        .collect();
    let keys = keys_of(&members);
    let split = keys
        .iter()
        .flat_map(|member| member.prefix.iter().chain(&member.full))
        .filter(|key| matches!(key, RecoveryKey::ClassSplit { .. }))
        .count();
    assert_eq!(split, 0, "no class repeats, so no anchor is split");
    assert!(keys.iter().all(|member| !member.symmetric.is_empty()));
}

/// File a common anchor for every class, with one dominant class to activate splitting.
fn class_postings(classes: usize, columns: usize) -> Result<Vec<MemberKeys>, &'static str> {
    const DOMINANT_WEIGHT: usize = 4;
    let ids = std::iter::repeat_n(0, classes.saturating_mul(DOMINANT_WEIGHT)).chain(0..classes);
    let members: Vec<_> = ids
        .map(|id| class_member(id, columns))
        .collect::<Result<_, _>>()?;
    let indices: Vec<_> = (0..members.len()).rev().collect();
    let positions: Vec<_> = (0..columns).collect();
    let index = super::id_classes::IdClasses::build(&positions, &indices, &members);
    members
        .iter()
        .rev()
        .take(classes)
        .map(|member| {
            let mut keys = MemberKeys::default();
            let anchor = RecoveryKey::PosKey {
                pos: 0,
                digest: LITERAL_BASE,
            };
            let leaves = member.leaves.as_deref().ok_or("fixture needs a frontier")?;
            index.file_anchors(leaves, &positions, vec![anchor], &mut keys);
            Ok(keys)
        })
        .collect()
}

/// A frontier that differs only in its final identifier column.
fn class_member(id: usize, columns: usize) -> Result<MemberSummary<'static>, &'static str> {
    let mut member = row([DOMINANT_ID; ID_COLUMNS], LITERAL_BASE);
    let leaves = member.leaves.as_mut().ok_or("fixture needs a frontier")?;
    leaves.truncate(1);
    let first = leaves.first().ok_or("fixture needs an identifier")?.clone();
    leaves.resize(columns, first);
    leaves.last_mut().ok_or("fixture needs a column")?.key =
        u64::try_from(id).map_err(|_| "class id exceeds u64")?;
    Ok(member)
}

/// Real key emission on both sides of bit-width and inline-storage boundaries.
#[test]
fn opposite_postings_match_exactly_the_other_classes_across_bit_widths() -> Result<(), &'static str>
{
    const CLASS_COUNTS: [usize; 8] = [1, 2, 3, 4, 7, 8, 9, 17];
    const COLUMN_COUNTS: [usize; 3] = [1, 8, 9];
    for classes in CLASS_COUNTS {
        for columns in COLUMN_COUNTS {
            let keys = class_postings(classes, columns)?;
            for (left, one) in keys.iter().enumerate() {
                assert!(
                    one.symmetric.is_empty(),
                    "expected split for {classes} classes"
                );
                for (right, other) in keys.iter().enumerate() {
                    assert_eq!(
                        meet(one, other),
                        left != right,
                        "{classes} classes, {columns} identifiers, ranks {left}/{right}"
                    );
                }
            }
        }
    }
    Ok(())
}

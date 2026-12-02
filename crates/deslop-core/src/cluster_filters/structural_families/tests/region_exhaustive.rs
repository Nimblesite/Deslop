//! [PIPELINE-CLUSTER-ELECT-EXHAUSTIVE] Bounded model check of the weld
//! split: every placement of three two-member families over [`SPANS`] in
//! [`FILES`] files is split in every family order. Mutual coverage is not
//! transitive, so the intermediate regions can differ by order; what the
//! split publishes must not.

use std::collections::BTreeSet;

use super::super::{holds_a_weld, regions};
use crate::{
    ast::ByteRange,
    fingerprint::Fingerprint,
    state::{FileId, FileRegistry},
};

/// Byte spans a member may take: overlapping, adjacent and enclosing.
const SPANS: [(usize, usize); 4] = [(0, 10), (5, 15), (10, 20), (0, 20)];

/// Files a member may sit in.
const FILES: usize = 2;

/// Families per placement.
const FAMILIES: usize = 3;

/// Members per family.
const FAMILY_SIZE: usize = 2;

/// Nodes per member; the partition never reads it.
const NODE_COUNT: usize = 40;

/// Every order of three families.
const ORDERS: [[usize; FAMILIES]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

/// Every place a member may take: a span in a file.
fn places() -> Vec<(usize, (usize, usize))> {
    (0..FILES)
        .flat_map(|file| SPANS.iter().map(move |span| (file, *span)))
        .collect()
}

/// Every placement: one place per member, `places^members` in all.
fn placements() -> impl Iterator<Item = Vec<(usize, (usize, usize))>> {
    let places = places();
    let members = FAMILIES.saturating_mul(FAMILY_SIZE);
    let count = u32::try_from(members)
        .ok()
        .and_then(|exponent| places.len().checked_pow(exponent))
        .unwrap_or(0);
    (0..count).map(move |code| {
        let mut rest = code;
        (0..members)
            .filter_map(|_| {
                let place = rest
                    .checked_rem(places.len())
                    .and_then(|digit| places.get(digit));
                rest = rest.checked_div(places.len()).unwrap_or(0);
                place.copied()
            })
            .collect()
    })
}

/// One fingerprint per placed member.
fn fingerprints(files: &[FileId], placed: &[(usize, (usize, usize))]) -> Vec<Fingerprint> {
    placed
        .iter()
        .filter_map(|(file, (start, end))| {
            Some(Fingerprint {
                hash: [0_u8; 32],
                file_id: *files.get(*file)?,
                byte_range: ByteRange {
                    start: *start,
                    end: *end,
                },
                node_count: NODE_COUNT,
            })
        })
        .collect()
}

/// The partition as an order-free set of member sets.
fn partition(regions: Vec<Vec<usize>>) -> BTreeSet<BTreeSet<usize>> {
    regions
        .into_iter()
        .map(|region| region.into_iter().collect())
        .collect()
}

/// What the split publishes for one placement when its families arrive in
/// `order`: the regions when they hold a weld, nothing when the component
/// stays whole.
fn partition_in(order: [usize; FAMILIES], prints: &[Fingerprint]) -> BTreeSet<BTreeSet<usize>> {
    let families: Vec<Vec<usize>> = order
        .iter()
        .map(|family| {
            let first = family.saturating_mul(FAMILY_SIZE);
            (first..first.saturating_add(FAMILY_SIZE)).collect()
        })
        .collect();
    let slices: Vec<&[usize]> = families.iter().map(Vec::as_slice).collect();
    let found = regions(&slices, prints);
    if holds_a_weld(&found, prints) {
        partition(found)
    } else {
        BTreeSet::new()
    }
}

/// [PIPELINE-DETERMINISM] Whether a component splits, and into what, is a
/// property of its families, never of the order they were met in.
#[test]
fn the_split_does_not_depend_on_family_order() {
    let mut registry = FileRegistry::new();
    let files: Vec<FileId> = (0..FILES)
        .map(|file| registry.register(format!("case{file}.cs").into()))
        .collect();
    let mut checked = 0_usize;
    let mut first_violation = None;
    for spans in placements() {
        let prints = fingerprints(&files, &spans);
        let partitions: BTreeSet<_> = ORDERS
            .iter()
            .map(|order| partition_in(*order, &prints))
            .collect();
        checked = checked.saturating_add(1);
        if partitions.len() > 1 && first_violation.is_none() {
            first_violation = Some(format!("{spans:?} -> {partitions:?}"));
        }
    }
    assert_eq!(
        checked, EXPECTED_PLACEMENTS,
        "the enumeration must be complete"
    );
    assert_eq!(first_violation, None, "order-dependent region partition");
}

/// Eight places for each of six members: 8^6.
const EXPECTED_PLACEMENTS: usize = 262_144;

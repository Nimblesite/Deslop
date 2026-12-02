//! [CLONE-KIND-FOLD-EXHAUSTIVE] Bounded model check of the fold: every
//! symmetric relation matrix over [`MEMBERS`] members — each pair
//! unmeasured or any of the five kinds — is folded and checked against the
//! fold's contract. Exhaustive over the bound, not sampled: a property that
//! holds here holds for every component of that size.

use std::collections::BTreeMap;

use super::{group_members, KindGroup};
use crate::buckets::ClusterKind;

/// Component size the check enumerates completely.
const MEMBERS: usize = 4;

/// Every value one comparison can take.
const RELATIONS: [Option<ClusterKind>; 6] = [
    None,
    Some(ClusterKind::StructuralOnly),
    Some(ClusterKind::LooselySimilar),
    Some(ClusterKind::SameBehavior),
    Some(ClusterKind::NearlyIdentical),
    Some(ClusterKind::Identical),
];

/// One relation matrix, keyed by `(smaller, larger)` member.
type Matrix = BTreeMap<(usize, usize), Option<ClusterKind>>;

/// Every unordered member pair.
fn pairs() -> Vec<(usize, usize)> {
    (0..MEMBERS)
        .flat_map(|left| (left.saturating_add(1)..MEMBERS).map(move |right| (left, right)))
        .collect()
}

/// Every relation matrix over [`MEMBERS`] members.
fn matrices() -> impl Iterator<Item = Matrix> {
    let pairs = pairs();
    (0..matrix_count(pairs.len())).map(move |code| decode(code, &pairs))
}

/// How many matrices `pairs` pairs span: one digit per pair, base six.
fn matrix_count(pairs: usize) -> usize {
    u32::try_from(pairs)
        .ok()
        .and_then(|exponent| RELATIONS.len().checked_pow(exponent))
        .unwrap_or_default()
}

/// The matrix whose base-six digits, least significant first, are `code`.
fn decode(code: usize, pairs: &[(usize, usize)]) -> Matrix {
    pairs
        .iter()
        .scan(code, |rest, pair| {
            let relation = rest
                .checked_rem(RELATIONS.len())
                .and_then(|digit| RELATIONS.get(digit))
                .copied()
                .flatten();
            *rest = rest.checked_div(RELATIONS.len()).unwrap_or_default();
            Some((*pair, relation))
        })
        .collect()
}

/// The matrix's relation between two members.
fn relation(matrix: &Matrix, left: usize, right: usize) -> Option<ClusterKind> {
    matrix
        .get(&(left.min(right), left.max(right)))
        .copied()
        .flatten()
}

/// The fold of one matrix.
fn fold(matrix: &Matrix) -> Vec<KindGroup> {
    let members: Vec<usize> = (0..MEMBERS).collect();
    group_members(&members, |left, right| relation(matrix, left, right))
}

/// Matrices whose fold breaks `holds`, with the first counterexample.
fn violations(holds: impl Fn(&Matrix, &[KindGroup]) -> bool) -> (usize, Option<String>) {
    matrices().fold((0, None), |(count, first), matrix| {
        let groups = fold(&matrix);
        if holds(&matrix, &groups) {
            return (count, first);
        }
        (
            count.saturating_add(1),
            first.or_else(|| Some(format!("{matrix:?} -> {groups:?}"))),
        )
    })
}

/// Clone pairs of a matrix with their kind.
fn clone_pairs(matrix: &Matrix) -> impl Iterator<Item = (usize, usize, ClusterKind)> + '_ {
    matrix.iter().filter_map(|((left, right), kind)| {
        kind.filter(|kind| kind.is_clone())
            .map(|kind| (*left, *right, kind))
    })
}

/// Clone groups holding both members.
fn holding(groups: &[KindGroup], left: usize, right: usize) -> Vec<ClusterKind> {
    groups
        .iter()
        .filter(|(members, kind)| {
            kind.is_clone() && members.contains(&left) && members.contains(&right)
        })
        .map(|(_, kind)| *kind)
        .collect()
}

/// Soundness: a group claims only relations measured against its
/// reference, and its kind is exactly the weakest of them.
#[test]
fn every_group_states_only_measured_relations_to_its_reference() {
    let (count, first) = violations(|matrix, groups| {
        groups.iter().all(|(members, kind)| {
            let Some((reference, rest)) = members.split_first() else {
                return false;
            };
            let measured: Option<Vec<ClusterKind>> = rest
                .iter()
                .map(|member| relation(matrix, *reference, *member))
                .collect();
            measured.is_some_and(|found| {
                found.iter().fold(ClusterKind::Identical, |weakest, next| {
                    weakest.weaker(*next)
                }) == *kind
            })
        })
    });
    assert_eq!(count, 0, "first unsound fold: {first:?}");
}

/// Completeness: every measured clone relation is published inside some
/// clone group — a pair the fold drops is a false negative.
#[test]
fn every_measured_clone_pair_is_published() {
    let (count, first) = violations(|matrix, groups| {
        clone_pairs(matrix).all(|(left, right, _)| !holding(groups, left, right).is_empty())
    });
    assert_eq!(count, 0, "first dropped clone pair: {first:?}");
}

/// Strength: every measured clone relation is published in a group at
/// least as strong — an identical pair shown only inside a Similar group
/// is a near-copy reported as a weaker finding.
#[test]
fn every_measured_clone_pair_is_published_at_its_own_strength() {
    let (count, first) = violations(|matrix, groups| {
        clone_pairs(matrix).all(|(left, right, kind)| {
            holding(groups, left, right)
                .iter()
                .any(|group| group.weaker(kind) == kind)
        })
    });
    assert_eq!(
        count, 0,
        "first pair published below its strength: {first:?}"
    );
}

/// Minimality: no group's relations are all restated, at least as
/// strongly, by another group of the same clone-ness — a redundant group
/// is the same finding listed twice.
#[test]
fn no_group_is_restated_by_another() {
    let (count, first) = violations(|_, groups| {
        groups.iter().enumerate().all(|(position, group)| {
            !groups.iter().enumerate().any(|(other, container)| {
                other != position
                    && container.1.is_clone() == group.1.is_clone()
                    && container.1.strength() >= group.1.strength()
                    && super::covers_relations(container, group)
            })
        })
    });
    assert_eq!(count, 0, "first redundant group: {first:?}");
}

/// Nesting: no clone group's members all sit inside another clone group
/// at least as strong. Judged on member sets alone, independent of the
/// fold's own `covers_relations`: two findings where one lists a subset
/// of the other's copies at no stronger kind show one duplication twice
/// and count its mass twice ([RANK-MASS-SUM]).
#[test]
fn no_clone_group_nests_inside_another_at_least_as_strong() {
    let (count, first) = violations(|_, groups| {
        groups.iter().enumerate().all(|(position, group)| {
            !groups.iter().enumerate().any(|(other, container)| {
                other != position
                    && group.1.is_clone()
                    && container.1.is_clone()
                    && container.1.strength() >= group.1.strength()
                    && group.0.iter().all(|member| container.0.contains(member))
            })
        })
    });
    assert_eq!(count, 0, "first nested clone group: {first:?}");
}

/// Information: every measured shape-only relation sits in an
/// informational group, and no informational group claims a clone
/// relation to its reference — shape-only stays its own finding.
#[test]
fn every_shape_only_pair_is_published_as_information() {
    let (count, first) = violations(|matrix, groups| {
        let shape_only = Some(ClusterKind::StructuralOnly);
        let published =
            matrix
                .iter()
                .filter(|(_, kind)| **kind == shape_only)
                .all(|((left, right), _)| {
                    groups.iter().any(|(members, kind)| {
                        !kind.is_clone() && members.contains(left) && members.contains(right)
                    })
                });
        let pure = groups
            .iter()
            .filter(|(_, kind)| !kind.is_clone())
            .all(|(members, _)| {
                members.split_first().is_some_and(|(reference, rest)| {
                    rest.iter()
                        .all(|member| relation(matrix, *reference, *member) == shape_only)
                })
            });
        published && pure
    });
    assert_eq!(count, 0, "first lost or impure shape-only group: {first:?}");
}

/// Every relation for each of the six pairs of four members: 6^6.
const EXPECTED_MATRICES: usize = 46_656;

/// The check is exhaustive only if it enumerates every matrix; an empty
/// enumeration would pass every property vacuously.
#[test]
fn the_enumeration_covers_every_relation_matrix() {
    let distinct: std::collections::BTreeSet<Vec<Option<u8>>> = matrices()
        .map(|matrix| {
            matrix
                .into_values()
                .map(|kind| kind.map(ClusterKind::strength))
                .collect()
        })
        .collect();
    assert_eq!(distinct.len(), EXPECTED_MATRICES);
    assert_eq!(matrices().count(), EXPECTED_MATRICES);
}

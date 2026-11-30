//! [CLONE-KIND-FOLD] Keep established copies when a shape family contains unrelated members.

use std::collections::{BTreeMap, BTreeSet};

use super::ClusterKind;

/// Reference occurrence first, followed only by established matching members.
pub(crate) type KindGroup = (Vec<usize>, ClusterKind);

/// Every clone kind, strongest first: the levels the fold covers in turn.
const CLONE_LEVELS: [ClusterKind; 4] = [
    ClusterKind::Identical,
    ClusterKind::NearlyIdentical,
    ClusterKind::SameBehavior,
    ClusterKind::LooselySimilar,
];

/// Each measured relation, keyed by `(smaller, larger)` member.
type Relations = BTreeMap<(usize, usize), ClusterKind>;

/// Forms clone groups and informational groups without treating missing
/// edges as copies ([CLONE-KIND-FOLD-EXHAUSTIVE]).
///
/// Each clone level is a star cover: while a relation of exactly that kind
/// sits in no group, the smallest member holding one becomes a reference,
/// and its group is every member related to it at that kind or stronger.
/// The star is at least as strong as the level, so it closes every open
/// relation between two of its members, not only those to its reference.
/// Every group states only relations measured against its reference, every
/// measured clone relation lands in a group, and each lands in a group as
/// strong as itself.
pub(crate) fn group_members(
    members: &[usize],
    mut compare: impl FnMut(usize, usize) -> Option<ClusterKind>,
) -> Vec<KindGroup> {
    let relations = measure(members, &mut compare);
    let mut groups = BTreeMap::new();
    for level in CLONE_LEVELS {
        cover_level(members, &relations, level, &mut groups);
    }
    for &reference in members {
        let information = star(reference, members, &relations, |kind| !kind.is_clone());
        if information.0.len() > 1 {
            insert_group(&mut groups, information);
        }
    }
    groups.into_values().collect()
}

/// Every pair's relation, measured once.
fn measure(
    members: &[usize],
    compare: &mut impl FnMut(usize, usize) -> Option<ClusterKind>,
) -> Relations {
    members
        .iter()
        .enumerate()
        .flat_map(|(position, left)| {
            members
                .iter()
                .skip(position.saturating_add(1))
                .map(move |right| (*left, *right))
        })
        .filter_map(|(left, right)| {
            let pair = (left.min(right), left.max(right));
            compare(pair.0, pair.1).map(|kind| (pair, kind))
        })
        .collect()
}

/// The relation between two members, in either order.
fn relation(relations: &Relations, left: usize, right: usize) -> Option<ClusterKind> {
    relations.get(&(left.min(right), left.max(right))).copied()
}

/// Publishes stars until every relation of exactly `level` that no
/// stronger group already holds sits in one.
fn cover_level(
    members: &[usize],
    relations: &Relations,
    level: ClusterKind,
    groups: &mut BTreeMap<Vec<usize>, KindGroup>,
) {
    let mut open: BTreeSet<(usize, usize)> = relations
        .iter()
        .filter(|(pair, kind)| **kind == level && !held_together(groups, **pair))
        .map(|(pair, _)| *pair)
        .collect();
    while let Some(clones) = widest_star(&open, members, relations, level) {
        open.retain(|pair| !holds_pair(&clones, *pair));
        insert_group(groups, clones);
    }
}

/// Whether a published clone group already holds both members of `pair`.
fn held_together(groups: &BTreeMap<Vec<usize>, KindGroup>, pair: (usize, usize)) -> bool {
    groups
        .values()
        .any(|group| group.1.is_clone() && holds_pair(group, pair))
}

/// Whether `group` lists both members of `pair`.
fn holds_pair(group: &KindGroup, (left, right): (usize, usize)) -> bool {
    group.0.contains(&left) && group.0.contains(&right)
}

/// The star at `level` closing the most open relations, the smallest
/// reference on a tie. The widest star first leaves no narrower star of
/// the same level nested inside it.
fn widest_star(
    open: &BTreeSet<(usize, usize)>,
    members: &[usize],
    relations: &Relations,
    level: ClusterKind,
) -> Option<KindGroup> {
    let references: BTreeSet<usize> = open.iter().flat_map(|(l, r)| [*l, *r]).collect();
    let admits = |kind: ClusterKind| kind.strength() >= level.strength();
    references
        .into_iter()
        .map(|reference| star(reference, members, relations, admits))
        .map(|group| (closes(open, &group), group))
        .fold(None, |best, (closed, group)| match best {
            Some((most, _)) if most >= closed => best,
            _ => Some((closed, group)),
        })
        .map(|(_, group)| group)
}

/// How many of the open relations `group` closes.
fn closes(open: &BTreeSet<(usize, usize)>, group: &KindGroup) -> usize {
    open.iter().filter(|pair| holds_pair(group, **pair)).count()
}

/// `reference` followed by every member whose relation to it `admits`,
/// described by the weakest of those relations.
fn star(
    reference: usize,
    members: &[usize],
    relations: &Relations,
    admits: impl Fn(ClusterKind) -> bool,
) -> KindGroup {
    members
        .iter()
        .filter(|member| **member != reference)
        .filter_map(|member| {
            relation(relations, reference, *member)
                .filter(|kind| admits(*kind))
                .map(|kind| (*member, kind))
        })
        .fold((vec![reference], ClusterKind::Identical), admit)
}

/// `group` with `member` joined, described by the weaker of the two kinds.
fn admit((mut group, weakest): KindGroup, (member, kind): (usize, ClusterKind)) -> KindGroup {
    group.push(member);
    (group, weakest.weaker(kind))
}

/// Identical membership is one finding, regardless of its selected reference.
fn insert_group(groups: &mut BTreeMap<Vec<usize>, KindGroup>, group: KindGroup) {
    if groups.values().any(|existing| restates(existing, &group)) {
        return;
    }
    groups.retain(|_, existing| !restates(&group, existing));
    let mut key = group.0.clone();
    key.sort_unstable();
    let _entry = groups.entry(key).or_insert(group);
}

/// Whether `container` already states every relation of `group` at least
/// as strongly: the same clone-ness, a kind no weaker, and each of the
/// group's reference-to-member relations among its own.
fn restates(container: &KindGroup, group: &KindGroup) -> bool {
    container.1.is_clone() == group.1.is_clone()
        && container.1.strength() >= group.1.strength()
        && covers_relations(container, group)
}

/// Every removed reference-to-member relation must already be represented.
fn covers_relations(container: &KindGroup, subset: &KindGroup) -> bool {
    let Some((reference, members)) = subset.0.split_first() else {
        return false;
    };
    let Some((cover_reference, cover_members)) = container.0.split_first() else {
        return false;
    };
    members.iter().all(|member| {
        (reference == cover_reference && cover_members.contains(member))
            || (member == cover_reference && cover_members.contains(reference))
    })
}

#[cfg(test)]
#[path = "grouping/exhaustive.rs"]
mod exhaustive;

#[cfg(test)]
mod tests {
    use super::*;
    const EXPECTED_MIXED_GROUPS: usize = 2;

    #[test]
    fn unrelated_reference_does_not_hide_the_copied_subset() {
        let groups = group_members(&[0, 1, 2], |left, right| {
            Some(if left == 0 || right == 0 {
                ClusterKind::StructuralOnly
            } else {
                ClusterKind::NearlyIdentical
            })
        });
        assert!(groups.contains(&(vec![1, 2], ClusterKind::NearlyIdentical)));
        assert!(groups.contains(&(vec![0, 1, 2], ClusterKind::StructuralOnly)));
        assert_eq!(
            groups.len(),
            EXPECTED_MIXED_GROUPS,
            "one complete informational group and the real copied subset"
        );
    }

    #[test]
    fn rejected_endpoint_cannot_become_a_similar_clone() {
        let groups = group_members(&[0, 1, 2], |left, right| {
            ((left == 0 && right == 1) || (left == 1 && right == 0))
                .then_some(ClusterKind::NearlyIdentical)
        });
        assert_eq!(groups, vec![(vec![0, 1], ClusterKind::NearlyIdentical)]);
    }

    #[test]
    fn a_weak_member_does_not_hide_the_near_copies_it_joins() {
        let groups = group_members(&[0, 1, 2, 3], |left, right| {
            Some(if left == 0 || right == 0 {
                ClusterKind::LooselySimilar
            } else {
                ClusterKind::NearlyIdentical
            })
        });
        assert_eq!(
            groups,
            vec![
                (vec![0, 1, 2, 3], ClusterKind::LooselySimilar),
                (vec![1, 2, 3], ClusterKind::NearlyIdentical),
            ]
        );
    }
}

//! [CLONE-KIND-FOLD] Keep established copies when a shape family contains unrelated members.

use std::collections::BTreeMap;

use super::ClusterKind;

/// Chunked upper-triangular pair relation storage.
#[path = "grouping/relations.rs"]
mod relations;
use relations::{encode_kind, Relations};

/// Reference occurrence first, followed only by established matching members.
pub(crate) type KindGroup = (Vec<usize>, ClusterKind);

/// Every clone kind, strongest first: the levels the fold covers in turn.
const CLONE_LEVELS: [ClusterKind; 4] = [
    ClusterKind::Identical,
    ClusterKind::NearlyIdentical,
    ClusterKind::SameBehavior,
    ClusterKind::LooselySimilar,
];

/// Minimum members before emitting a `grouping relations measured` info event.
const LOG_PAIRS_MIN_MEMBERS: usize = 128;

/// Which side of the clone / informational boundary a fold materialises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupSide {
    /// Both clone and informational groups (default for full folds and tests).
    All,
    /// Only clone groups (`Identical`, `NearlyIdentical`, `SameBehavior`, `LooselySimilar`).
    ClonesOnly,
    /// Only informational (`StructuralOnly`) groups.
    InformationOnly,
}

impl GroupSide {
    /// Whether `kind` belongs to this side of the clone / informational boundary.
    #[must_use]
    pub const fn matches(self, kind: ClusterKind) -> bool {
        match self {
            Self::All => true,
            Self::ClonesOnly => kind.is_clone(),
            Self::InformationOnly => !kind.is_clone(),
        }
    }
}

/// Forms clone groups and informational groups without treating missing
/// edges as copies ([CLONE-KIND-FOLD-EXHAUSTIVE]).
#[cfg(test)]
pub(crate) fn group_members(
    members: &[usize],
    mut compare: impl FnMut(usize, usize) -> Option<ClusterKind>,
) -> Vec<KindGroup> {
    let mut relations = Relations::measure(members, &mut compare);
    finish_groups(members, &mut relations, GroupSide::All)
}

/// Like [`group_members`] but computes only the requested [`GroupSide`].
pub(crate) fn group_members_for(
    members: &[usize],
    side: GroupSide,
    mut compare: impl FnMut(usize, usize) -> Option<ClusterKind>,
) -> Vec<KindGroup> {
    let mut relations = Relations::measure(members, &mut compare);
    finish_groups(members, &mut relations, side)
}

/// Parallel twin of [`group_members_for`] that shards `measure` rows across the
/// Step 1 worker pool while producing the exact same groups in the exact same order.
pub(crate) fn group_members_parallel<W: Send>(
    members: &[usize],
    side: GroupSide,
    open: &(impl Fn() -> W + Sync),
    compare: &(impl Fn(&mut W, usize, usize) -> Option<ClusterKind> + Sync),
) -> Result<Vec<KindGroup>, crate::CoreError> {
    let mut relations = Relations::measure_parallel(members, open, compare)?;
    Ok(finish_groups(members, &mut relations, side))
}

/// Runs star cover and/or informational grouping over pre-measured `relations`.
fn finish_groups(members: &[usize], relations: &mut Relations, side: GroupSide) -> Vec<KindGroup> {
    let mut groups: BTreeMap<Vec<usize>, KindGroup> = BTreeMap::new();
    let mut order: Vec<usize> = (0..members.len()).collect();
    order.sort_by_key(|&pos| (members.get(pos).copied().unwrap_or(0), pos));
    if side != GroupSide::InformationOnly {
        for level in CLONE_LEVELS {
            if relations.count_of(level) > 0 {
                cover_level(members, &order, relations, level, &mut groups);
            }
        }
    }
    if side != GroupSide::ClonesOnly && relations.count_of(ClusterKind::StructuralOnly) > 0 {
        collect_information_groups(members, &order, relations, &mut groups);
    }
    if members.len() > LOG_PAIRS_MIN_MEMBERS {
        tracing::info!(
            members = members.len(),
            pairs = relations.total_pairs(),
            groups = groups.len(),
            "grouping relations measured"
        );
    }
    groups.into_values().collect()
}

/// Publishes stars until every relation of exact `level` sits in one, scanning
/// local positions in ascending canonical member-id order without materialising
/// a quadratic open-pair list.
fn cover_level(
    members: &[usize],
    order: &[usize],
    relations: &mut Relations,
    level: ClusterKind,
    groups: &mut BTreeMap<Vec<usize>, KindGroup>,
) {
    let target = encode_kind(Some(level));
    let mut remaining = relations.count_of(level);
    for &ref_pos in order {
        if remaining == 0 {
            break;
        }
        if !relations.has_open_pair(ref_pos, target) {
            continue;
        }
        let (positions, clones) = star(ref_pos, members, relations, |kind| {
            kind.strength() >= level.strength()
        });
        if positions.len() == members.len() {
            insert_group(groups, clones);
            break;
        }
        remaining = remaining.saturating_sub(relations.close_pairs(&positions, target));
        insert_group(groups, clones);
    }
}

/// Publishes informational (`StructuralOnly`) star groups via star cover,
/// closing every covered `StructuralOnly` pair so families with identical twin
/// pairs emit `O(1)` covering stars instead of `O(N)` near-identical copies (#566).
fn collect_information_groups(
    members: &[usize],
    order: &[usize],
    relations: &mut Relations,
    groups: &mut BTreeMap<Vec<usize>, KindGroup>,
) {
    if relations.count_of(ClusterKind::StructuralOnly) == relations.total_pairs()
        && members.len() > 1
    {
        let (_, information) = star(0, members, relations, |kind| !kind.is_clone());
        insert_group(groups, information);
        return;
    }
    let target = encode_kind(Some(ClusterKind::StructuralOnly));
    let mut remaining = relations.count_of(ClusterKind::StructuralOnly);
    for &ref_pos in order {
        if remaining == 0 {
            break;
        }
        if !relations.has_open_pair(ref_pos, target) {
            continue;
        }
        let (positions, information) = star(ref_pos, members, relations, |kind| !kind.is_clone());
        if positions.len() > 1 {
            remaining = remaining.saturating_sub(relations.close_pairs(&positions, target));
            insert_group(groups, information);
        }
    }
}

/// `reference` followed by every member whose relation to it `admits`,
/// described by the weakest of those relations, alongside their local indices.
fn star(
    ref_pos: usize,
    members: &[usize],
    relations: &Relations,
    admits: impl Fn(ClusterKind) -> bool,
) -> (Vec<usize>, KindGroup) {
    let Some(&reference) = members.get(ref_pos) else {
        return (Vec::new(), (Vec::new(), ClusterKind::Identical));
    };
    let mut positions = vec![ref_pos];
    let mut group = vec![reference];
    let mut weakest = ClusterKind::Identical;
    for (pos, &member) in members.iter().enumerate() {
        if pos == ref_pos {
            continue;
        }
        if let Some(kind) = relations.get(ref_pos, pos).filter(|kind| admits(*kind)) {
            positions.push(pos);
            group.push(member);
            weakest = weakest.weaker(kind);
        }
    }
    (positions, (group, weakest))
}

/// Identical membership is one finding, regardless of its selected reference.
fn insert_group(groups: &mut BTreeMap<Vec<usize>, KindGroup>, group: KindGroup) {
    let mut key = group.0.clone();
    key.sort_unstable();
    if !group.1.is_clone() && groups.contains_key(&key) {
        return;
    }
    if groups.iter().any(|(existing_key, existing)| {
        restates(existing_key, existing, &group) || nests(&key, &group, existing_key, existing)
    }) {
        return;
    }
    groups.retain(|existing_key, existing| {
        !restates(&key, &group, existing) && !nests(existing_key, existing, &key, &group)
    });
    let _entry = groups.entry(key).or_insert(group);
}

/// Whether `container` already states every relation of `group` at least
/// as strongly: the same clone-ness, a kind no weaker, and each of the
/// group's reference-to-member relations among its own.
fn restates(container_key: &[usize], container: &KindGroup, group: &KindGroup) -> bool {
    container.1.is_clone() == group.1.is_clone()
        && container.1.strength() >= group.1.strength()
        && covers_relations_sorted(container_key, container, group)
}

/// Whether clone group `inner` lists only members of clone group `outer`,
/// at no stronger kind: the same copies shown twice, counted twice.
fn nests(inner_key: &[usize], inner: &KindGroup, outer_key: &[usize], outer: &KindGroup) -> bool {
    inner.1.is_clone()
        && outer.1.is_clone()
        && outer.1.strength() >= inner.1.strength()
        && inner_key.len() <= outer_key.len()
        && is_sorted_subset(inner_key, outer_key)
}

/// True when sorted slice `inner` is a subset of sorted slice `outer` in `O(|inner| + |outer|)`.
fn is_sorted_subset(inner: &[usize], outer: &[usize]) -> bool {
    let mut outer_idx = 0_usize;
    for &item in inner {
        while let Some(&cand) = outer.get(outer_idx) {
            if cand < item {
                outer_idx = outer_idx.saturating_add(1);
            } else {
                break;
            }
        }
        if outer.get(outer_idx).copied() != Some(item) {
            return false;
        }
        outer_idx = outer_idx.saturating_add(1);
    }
    true
}

/// Every removed reference-to-member relation must already be represented,
/// using `container`'s pre-sorted member key for `O(log N)` lookups.
fn covers_relations_sorted(
    container_key: &[usize],
    container: &KindGroup,
    subset: &KindGroup,
) -> bool {
    let Some((reference, members)) = subset.0.split_first() else {
        return false;
    };
    let Some(&cover_reference) = container.0.first() else {
        return false;
    };
    if *reference == cover_reference {
        return members
            .iter()
            .all(|member| container_key.binary_search(member).is_ok());
    }
    if members.len() > 1 {
        return false;
    }
    members
        .iter()
        .all(|member| *member == cover_reference && container_key.binary_search(reference).is_ok())
}

/// Test-facing wrapper preserving the 2-argument signature read by `exhaustive.rs`.
#[cfg(test)]
fn covers_relations(container: &KindGroup, subset: &KindGroup) -> bool {
    let mut key = container.0.clone();
    key.sort_unstable();
    covers_relations_sorted(&key, container, subset)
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

    #[test]
    fn parallel_and_side_filtered_folds_match_sequential_across_chunk_boundaries(
    ) -> Result<(), crate::CoreError> {
        const MEMBER_COUNT: usize = 40;
        const ID_STRIDE: usize = 7;
        const MOD_BUCKETS: usize = 6;
        let members: Vec<usize> = (0..MEMBER_COUNT)
            .map(|idx| (MEMBER_COUNT - idx) * ID_STRIDE)
            .collect();
        let classify = |left: usize, right: usize| -> Option<ClusterKind> {
            match (left.wrapping_add(right.wrapping_mul(3))) % MOD_BUCKETS {
                0 => None,
                1 => Some(ClusterKind::Identical),
                2 => Some(ClusterKind::NearlyIdentical),
                3 => Some(ClusterKind::SameBehavior),
                4 => Some(ClusterKind::LooselySimilar),
                _ => Some(ClusterKind::StructuralOnly),
            }
        };
        let sequential = group_members(&members, classify);
        let parallel_all =
            group_members_parallel(&members, GroupSide::All, &|| (), &|(), l, r| classify(l, r))?;
        let parallel_clones =
            group_members_parallel(&members, GroupSide::ClonesOnly, &|| (), &|(), l, r| {
                classify(l, r)
            })?;
        let parallel_info =
            group_members_parallel(&members, GroupSide::InformationOnly, &|| (), &|(), l, r| {
                classify(l, r)
            })?;
        assert_eq!(parallel_all, sequential);
        let expected_clones: Vec<KindGroup> = sequential
            .iter()
            .filter(|(_, kind)| kind.is_clone())
            .cloned()
            .collect();
        let expected_info: Vec<KindGroup> = sequential
            .iter()
            .filter(|(_, kind)| !kind.is_clone())
            .cloned()
            .collect();
        assert_eq!(parallel_clones, expected_clones);
        assert_eq!(parallel_info, expected_info);
        Ok(())
    }

    #[test]
    fn large_full_cliques_fold_into_single_group() -> Result<(), crate::CoreError> {
        const CLIQUE_SIZE: usize = 300;
        let members: Vec<usize> = (0..CLIQUE_SIZE).collect();
        let clone_groups =
            group_members_parallel(&members, GroupSide::ClonesOnly, &|| (), &|(), _, _| {
                Some(ClusterKind::NearlyIdentical)
            })?;
        assert_eq!(
            clone_groups,
            vec![(members.clone(), ClusterKind::NearlyIdentical)]
        );
        let info_groups =
            group_members_parallel(&members, GroupSide::InformationOnly, &|| (), &|(), _, _| {
                Some(ClusterKind::StructuralOnly)
            })?;
        assert_eq!(info_groups, vec![(members, ClusterKind::StructuralOnly)]);
        Ok(())
    }

    #[test]
    fn each_unordered_pair_judged_once_and_information_uses_star_cover() {
        const SMALL_N: usize = 6;
        const EXPECTED_PAIR_CALLS: usize = SMALL_N * (SMALL_N - 1) / 2;
        const TWINS: usize = 40;
        let members: Vec<usize> = (0..SMALL_N).collect();
        let mut calls = 0_usize;
        let _groups = group_members_for(&members, GroupSide::InformationOnly, |left, right| {
            calls = calls.saturating_add(1);
            Some(if left / 2 == right / 2 {
                ClusterKind::Identical
            } else {
                ClusterKind::StructuralOnly
            })
        });
        assert_eq!(
            calls, EXPECTED_PAIR_CALLS,
            "every unordered pair is judged exactly once"
        );

        // 20 identical pairs (40 members): every cross-twin pair is StructuralOnly.
        // Star cover publishes 2 groups instead of 40 nearly-identical stars (#566).
        let twin_members: Vec<usize> = (0..TWINS).collect();
        let groups = group_members_for(&twin_members, GroupSide::InformationOnly, |left, right| {
            Some(if left / 2 == right / 2 {
                ClusterKind::Identical
            } else {
                ClusterKind::StructuralOnly
            })
        });
        assert_eq!(
            groups.len(),
            2,
            "star cover should cover 20 twin pairs in 2 informational groups, got {}",
            groups.len()
        );
        for left in 0..TWINS {
            for right in left.saturating_add(1)..TWINS {
                if left / 2 != right / 2 {
                    assert!(
                        groups
                            .iter()
                            .any(|(m, _)| m.contains(&left) && m.contains(&right)),
                        "missing StructuralOnly pair ({left}, {right})"
                    );
                }
            }
        }
    }
}

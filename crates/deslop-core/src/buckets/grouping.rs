//! [CLONE-KIND-FOLD] Keep established copies when a shape family contains unrelated members.

use std::collections::BTreeMap;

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

/// Compact 1-byte encoding of `Option<ClusterKind>` for dense upper-triangular storage.
const KIND_NONE: u8 = 0;
/// Row chunk size when sharding a large cluster's triangular matrix across workers.
const PARALLEL_ROW_CHUNK: usize = 16;
/// Minimum members before emitting a `grouping relations measured` info event.
const LOG_PAIRS_MIN_MEMBERS: usize = 128;
/// Encoded `ClusterKind::Identical`.
const KIND_IDENTICAL: u8 = 1;
/// Encoded `ClusterKind::NearlyIdentical`.
const KIND_NEARLY_IDENTICAL: u8 = 2;
/// Encoded `ClusterKind::SameBehavior`.
const KIND_SAME_BEHAVIOR: u8 = 3;
/// Encoded `ClusterKind::LooselySimilar`.
const KIND_LOOSELY_SIMILAR: u8 = 4;
/// Encoded `ClusterKind::StructuralOnly`.
const KIND_STRUCTURAL_ONLY: u8 = 5;

/// Encodes `Option<ClusterKind>` into one byte.
const fn encode_kind(kind: Option<ClusterKind>) -> u8 {
    match kind {
        None => KIND_NONE,
        Some(ClusterKind::Identical) => KIND_IDENTICAL,
        Some(ClusterKind::NearlyIdentical) => KIND_NEARLY_IDENTICAL,
        Some(ClusterKind::SameBehavior) => KIND_SAME_BEHAVIOR,
        Some(ClusterKind::LooselySimilar) => KIND_LOOSELY_SIMILAR,
        Some(ClusterKind::StructuralOnly) => KIND_STRUCTURAL_ONLY,
    }
}

/// Decodes one byte back into `Option<ClusterKind>`.
const fn decode_kind(code: u8) -> Option<ClusterKind> {
    match code {
        KIND_IDENTICAL => Some(ClusterKind::Identical),
        KIND_NEARLY_IDENTICAL => Some(ClusterKind::NearlyIdentical),
        KIND_SAME_BEHAVIOR => Some(ClusterKind::SameBehavior),
        KIND_LOOSELY_SIMILAR => Some(ClusterKind::LooselySimilar),
        KIND_STRUCTURAL_ONLY => Some(ClusterKind::StructuralOnly),
        _ => None,
    }
}

/// Dense upper-triangular pair relation matrix over `0..count` (`1` byte per pair,
/// `O(1)` lookup, zero `BTreeMap` node overhead).
struct Relations {
    /// Number of members in the cluster.
    count: usize,
    /// Packed `ClusterKind` codes for `(row, col)` with `0 <= row < col < count`.
    cells: Vec<u8>,
    /// Per-encoded-kind pair counts (`1..=5`) to skip absent levels in `O(1)`.
    kind_counts: [usize; 6],
}

impl Relations {
    /// Measures every pair `(row, col)` once in slice order.
    fn measure(
        members: &[usize],
        compare: &mut impl FnMut(usize, usize) -> Option<ClusterKind>,
    ) -> Self {
        let count = members.len();
        let total = count.saturating_mul(count.saturating_sub(1)) / 2;
        let mut cells = Vec::with_capacity(total);
        let mut kind_counts = [0_usize; 6];
        for (row, &left) in members.iter().enumerate() {
            for &right in members.iter().skip(row.saturating_add(1)) {
                let code = encode_kind(compare(left.min(right), left.max(right)));
                cells.push(code);
                if let Some(slot) = kind_counts.get_mut(usize::from(code)) {
                    *slot = slot.saturating_add(1);
                }
            }
        }
        Self {
            count,
            cells,
            kind_counts,
        }
    }

    /// Measures every pair `(row, col)` across workers in chunks of rows,
    /// reassembling rows in exact `0..count` order ([PIPELINE-DETERMINISM]).
    fn measure_parallel<W: Send>(
        members: &[usize],
        open: &(impl Fn() -> W + Sync),
        compare: &(impl Fn(&mut W, usize, usize) -> Option<ClusterKind> + Sync),
    ) -> Result<Self, crate::CoreError> {
        let count = members.len();
        let row_indices: Vec<usize> = (0..count).collect();
        let workers = crate::shard::worker_count(count, std::num::NonZeroUsize::MIN);
        let (chunks, worker_states) = crate::shard::map_chunks(
            row_indices.chunks(PARALLEL_ROW_CHUNK),
            workers,
            open,
            |state, rows: &[usize]| measure_row_chunk(rows, members, state, compare),
        )?;
        drop(worker_states);
        let total = count.saturating_mul(count.saturating_sub(1)) / 2;
        let mut cells = Vec::with_capacity(total);
        let mut kind_counts = [0_usize; 6];
        for (chunk_cells, chunk_counts) in chunks {
            cells.extend_from_slice(&chunk_cells);
            for (dst, src) in kind_counts.iter_mut().zip(chunk_counts) {
                *dst = dst.saturating_add(src);
            }
        }
        Ok(Self {
            count,
            cells,
            kind_counts,
        })
    }

    /// Flat upper-triangular index for `row < col`.
    fn flat_index(&self, row: usize, col: usize) -> usize {
        let before = row.saturating_mul(
            self.count
                .saturating_mul(2)
                .saturating_sub(row)
                .saturating_sub(1),
        ) / 2;
        before.saturating_add(col.saturating_sub(row).saturating_sub(1))
    }

    /// The measured relation between local positions `left_pos` and `right_pos`.
    fn get(&self, left_pos: usize, right_pos: usize) -> Option<ClusterKind> {
        if left_pos == right_pos {
            return None;
        }
        let (row, col) = if left_pos < right_pos {
            (left_pos, right_pos)
        } else {
            (right_pos, left_pos)
        };
        self.cells
            .get(self.flat_index(row, col))
            .copied()
            .and_then(decode_kind)
    }

    /// Count of measured pairs having `kind`.
    fn count_of(&self, kind: ClusterKind) -> usize {
        self.kind_counts
            .get(usize::from(encode_kind(Some(kind))))
            .copied()
            .unwrap_or(0)
    }
}

/// Evaluates one chunk of upper-triangular rows `(row, col)` with `col > row`.
fn measure_row_chunk<W>(
    rows: &[usize],
    members: &[usize],
    state: &mut W,
    compare: &(impl Fn(&mut W, usize, usize) -> Option<ClusterKind> + Sync),
) -> (Vec<u8>, [usize; 6]) {
    let mut cells = Vec::new();
    let mut counts = [0_usize; 6];
    for &row in rows {
        let Some(&left) = members.get(row) else {
            continue;
        };
        for &right in members.iter().skip(row.saturating_add(1)) {
            let code = encode_kind(compare(state, left.min(right), left.max(right)));
            cells.push(code);
            if let Some(slot) = counts.get_mut(usize::from(code)) {
                *slot = slot.saturating_add(1);
            }
        }
    }
    (cells, counts)
}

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
    let relations = Relations::measure(members, &mut compare);
    finish_groups(members, &relations)
}

/// Parallel twin of [`group_members`] that shards `measure` rows across the
/// Step 1 worker pool while producing the exact same groups in the exact same order.
pub(crate) fn group_members_parallel<W: Send>(
    members: &[usize],
    open: &(impl Fn() -> W + Sync),
    compare: &(impl Fn(&mut W, usize, usize) -> Option<ClusterKind> + Sync),
) -> Result<Vec<KindGroup>, crate::CoreError> {
    let relations = Relations::measure_parallel(members, open, compare)?;
    Ok(finish_groups(members, &relations))
}

/// Runs star cover + informational grouping over pre-measured `relations`.
fn finish_groups(members: &[usize], relations: &Relations) -> Vec<KindGroup> {
    let mut groups: BTreeMap<Vec<usize>, KindGroup> = BTreeMap::new();
    let mut in_group = vec![false; members.len()];
    for level in CLONE_LEVELS {
        if relations.count_of(level) > 0 {
            cover_level(members, relations, level, &mut in_group, &mut groups);
        }
    }
    if relations.count_of(ClusterKind::StructuralOnly) > 0 {
        for ref_pos in 0..members.len() {
            let (positions, information) =
                star(ref_pos, members, relations, |kind| !kind.is_clone());
            if positions.len() > 1 {
                insert_group(&mut groups, information);
            }
        }
    }
    if members.len() > LOG_PAIRS_MIN_MEMBERS {
        tracing::info!(
            members = members.len(),
            pairs = relations.cells.len(),
            groups = groups.len(),
            "grouping relations measured"
        );
    }
    groups.into_values().collect()
}

/// One open pair at `level`, ordered by canonical member IDs `(min_id, max_id)`.
type OpenPair = (usize, usize, usize, usize);

/// Publishes stars until every relation of exactly `level` sits in one.
fn cover_level(
    members: &[usize],
    relations: &Relations,
    level: ClusterKind,
    in_group: &mut [bool],
    groups: &mut BTreeMap<Vec<usize>, KindGroup>,
) {
    let mut open = collect_open_pairs(members, relations, level);
    while let Some(&(_, _, ref_pos, _)) = open.first() {
        let (positions, clones) = star(ref_pos, members, relations, |kind| {
            kind.strength() >= level.strength()
        });
        mark_positions(in_group, &positions, true);
        open.retain(|&(_, _, left_pos, right_pos)| {
            !(in_group.get(left_pos).copied().unwrap_or(false)
                && in_group.get(right_pos).copied().unwrap_or(false))
        });
        mark_positions(in_group, &positions, false);
        insert_group(groups, clones);
    }
}

/// Collects every pair with exact `level` sorted by `(min_member, max_member)`.
fn collect_open_pairs(
    members: &[usize],
    relations: &Relations,
    level: ClusterKind,
) -> Vec<OpenPair> {
    let target = encode_kind(Some(level));
    let mut open = Vec::with_capacity(relations.count_of(level));
    let mut flat = 0_usize;
    for (row, &left) in members.iter().enumerate() {
        for (col, &right) in members.iter().enumerate().skip(row.saturating_add(1)) {
            if relations.cells.get(flat).copied() == Some(target) {
                let entry = if left <= right {
                    (left, right, row, col)
                } else {
                    (right, left, col, row)
                };
                open.push(entry);
            }
            flat = flat.saturating_add(1);
        }
    }
    open.sort_unstable();
    open
}

/// Sets `in_group[pos] = value` for every `pos` in `positions`.
fn mark_positions(in_group: &mut [bool], positions: &[usize], value: bool) {
    for &pos in positions {
        if let Some(flag) = in_group.get_mut(pos) {
            *flag = value;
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
}

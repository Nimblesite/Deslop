//! Pure group-walk, workload-counting, and completeness helpers for copy
//! recovery ([FUSED-CANDIDATE-BUCKET-RECOVERY]).

use std::collections::{BTreeMap, HashSet};

use deslop_index::{gate_math::candidate_exists_sorted, recovery_index::join_components};

use super::{CopyWeld, Probed, MIN_RECOVERY_MEMBERS, PAIR_ENDPOINTS};
use crate::{
    fingerprint::Fingerprint,
    pair::{CandidatePair, FusedCluster},
};

/// The same-hash groups of a family that could still hold a pair, each paired
/// with its shared 32-byte AST hash.
pub(super) fn recovery_hash_groups_with_hash(
    family: &FusedCluster,
    fingerprints: &[Fingerprint],
) -> Vec<([u8; 32], Vec<usize>)> {
    if let Some((first, rest)) = family.members.split_first() {
        if let Some(first_fp) = fingerprints.get(*first) {
            let shared = first_fp.hash;
            if rest
                .iter()
                .all(|&member| fingerprints.get(member).is_some_and(|fp| fp.hash == shared))
            {
                return if family.members.len() >= PAIR_ENDPOINTS {
                    vec![(shared, family.members.clone())]
                } else {
                    Vec::new()
                };
            }
        }
    }
    let mut by_hash: BTreeMap<[u8; 32], Vec<usize>> = BTreeMap::new();
    for &member in &family.members {
        if let Some(fingerprint) = fingerprints.get(member) {
            by_hash.entry(fingerprint.hash).or_default().push(member);
        } else {
            tracing::error!(member, "copy recovery member outside fingerprint corpus");
        }
    }
    by_hash
        .into_iter()
        .filter(|(_, members)| members.len() >= PAIR_ENDPOINTS)
        .collect()
}

/// The first weld of `member` into `component`, skipping existing candidates.
fn first_weld(
    component: &[usize],
    member: usize,
    weld: &mut dyn CopyWeld,
    existing: &[CandidatePair],
    probed: &Probed,
) -> Option<CandidatePair> {
    component.iter().copied().find_map(|other| {
        if candidate_exists(existing, other, member) {
            return None;
        }
        probed.count();
        weld.weld(other, member)
    })
}

/// Walks one hash group for connectivity: each member is offered to the
/// members of every component it is not yet in, stopping at that
/// component's first weld, and every weld is emitted.
pub(super) fn connected_hash_pairs(
    members: &[usize],
    weld: &mut dyn CopyWeld,
    existing: &[CandidatePair],
    probed: &Probed,
) -> Vec<CandidatePair> {
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut pairs = Vec::new();
    for &member in members {
        let mut joined = Vec::new();
        for (index, component) in components.iter().enumerate() {
            if let Some(pair) = first_weld(component, member, weld, existing, probed) {
                pairs.push(pair);
                joined.push(index);
            }
        }
        join_components(&mut components, &joined, member);
    }
    pairs
}

/// Incremental twin of [`connected_hash_pairs`] for small groups: seeds
/// `components` from `settled_pairs` and probes only `unsettled` members
/// against every component they do not already belong to.
pub(super) fn connected_hash_pairs_incremental(
    members: &[usize],
    mut settled_pairs: Vec<CandidatePair>,
    unsettled: &[usize],
    weld: &mut dyn CopyWeld,
    existing: &[CandidatePair],
    probed: &Probed,
) -> Vec<CandidatePair> {
    if unsettled.is_empty() {
        return settled_pairs;
    }
    let mut components = seed_small_components(members, &settled_pairs, unsettled);
    for &member in unsettled {
        let own = components.iter().position(|comp| comp.contains(&member));
        let mut joined = Vec::new();
        for (index, component) in components.iter().enumerate() {
            if Some(index) == own {
                continue;
            }
            if let Some(pair) = first_weld_ordered(component, member, weld, existing, probed) {
                settled_pairs.push(pair);
                joined.push(index);
            }
        }
        merge_incremental_components(&mut components, own, &joined, member);
    }
    settled_pairs
}

/// Like [`first_weld`] when `member` may sort before `other`, ordering pair
/// endpoints as `(min, max)`.
fn first_weld_ordered(
    component: &[usize],
    member: usize,
    weld: &mut dyn CopyWeld,
    existing: &[CandidatePair],
    probed: &Probed,
) -> Option<CandidatePair> {
    component.iter().copied().find_map(|other| {
        let (lo, hi) = (other.min(member), other.max(member));
        if candidate_exists(existing, lo, hi) {
            return None;
        }
        probed.count();
        weld.weld(lo, hi)
    })
}

/// Builds connected components of `(members, settled_pairs)` for all settled
/// members (including split-component members) before incremental probing.
fn seed_small_components(
    members: &[usize],
    settled_pairs: &[CandidatePair],
    unsettled: &[usize],
) -> Vec<Vec<usize>> {
    let mut dsu = deslop_index::DisjointSets::new(members.len());
    let mut has_settled_edge = vec![false; members.len()];
    for pair in settled_pairs {
        if let (Ok(left), Ok(right)) = (
            members.binary_search(&pair.left),
            members.binary_search(&pair.right),
        ) {
            let _merged = dsu.union(left, right);
            if let Some(slot) = has_settled_edge.get_mut(left) {
                *slot = true;
            }
            if let Some(slot) = has_settled_edge.get_mut(right) {
                *slot = true;
            }
        }
    }
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (pos, &member) in members.iter().enumerate() {
        let in_unsettled = unsettled.binary_search(&member).is_ok();
        let has_edge = has_settled_edge.get(pos).copied().unwrap_or(false);
        if !in_unsettled || has_edge {
            by_root.entry(dsu.find(pos)).or_default().push(member);
        }
    }
    by_root.into_values().collect()
}

/// Merges `member` (and `own` component if already seeded) with `joined`.
fn merge_incremental_components(
    components: &mut Vec<Vec<usize>>,
    own: Option<usize>,
    joined: &[usize],
    member: usize,
) {
    let Some(own_idx) = own else {
        join_components(components, joined, member);
        return;
    };
    if joined.is_empty() {
        return;
    }
    let mut all = Vec::with_capacity(joined.len().saturating_add(1));
    all.push(own_idx);
    all.extend_from_slice(joined);
    all.sort_unstable();
    let Some((&first, rest)) = all.split_first() else {
        return;
    };
    let mut merged = Vec::new();
    for &idx in rest.iter().rev() {
        if idx < components.len() {
            merged.append(&mut components.remove(idx));
        }
    }
    if let Some(target) = components.get_mut(first) {
        target.append(&mut merged);
        target.sort_unstable();
    }
}

/// Whether `left` and `right` are already a candidate (`existing` is sorted).
pub(super) fn candidate_exists(existing: &[CandidatePair], left: usize, right: usize) -> bool {
    candidate_exists_sorted(existing, left, right, |pair| (pair.left, pair.right))
}

/// Unique valid edges must fill every possible member pair before we skip.
pub(super) fn has_missing_pair(family: &FusedCluster) -> bool {
    let count = family.members.len();
    if count < MIN_RECOVERY_MEMBERS {
        return false;
    }
    let Some(expected) = count
        .checked_mul(count.saturating_sub(1))
        .map(|edges| edges / PAIR_ENDPOINTS)
    else {
        return true;
    };
    family.edges.len() < expected || unique_valid_edges(family) < expected
}

/// Ignore duplicate, self, and out-of-component edges before skipping work.
fn unique_valid_edges(family: &FusedCluster) -> usize {
    let members: HashSet<_> = family.members.iter().copied().collect();
    family
        .edges
        .iter()
        .filter(|edge| {
            edge.left != edge.right && members.contains(&edge.left) && members.contains(&edge.right)
        })
        .map(|edge| (edge.left.min(edge.right), edge.left.max(edge.right)))
        .collect::<HashSet<_>>()
        .len()
}

/// [PERF-FLUTTER-TODO-OBSERVABILITY] Count the same-hash pairs in reach of
/// recovery without logging source paths or contents.
pub(super) fn recovery_workload(
    families: &[FusedCluster],
    fingerprints: &[Fingerprint],
) -> (usize, usize, usize) {
    families
        .iter()
        .filter(|family| has_missing_pair(family))
        .flat_map(|family| recovery_hash_groups_with_hash(family, fingerprints))
        .fold((0, 0, 0), |(groups, pairs, largest), (_, members)| {
            let count = members.len();
            let comparisons = count.saturating_mul(count.saturating_sub(1)) / PAIR_ENDPOINTS;
            (
                groups.saturating_add(1),
                pairs.saturating_add(comparisons),
                largest.max(count),
            )
        })
}

/// Emits one count-only event before a potentially expensive walk.
pub(super) fn log_recovery_workload(families: &[FusedCluster], fingerprints: &[Fingerprint]) {
    if !tracing::enabled!(tracing::Level::INFO) {
        return;
    }
    let (eligible, pairs_in_reach, max_members) = recovery_workload(families, fingerprints);
    tracing::info!(
        families = families.len(),
        eligible,
        pairs_in_reach,
        max_members,
        "copy recovery workload"
    );
}

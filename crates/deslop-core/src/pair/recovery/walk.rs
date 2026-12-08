//! Pure group-walk, workload-counting, and completeness helpers for copy
//! recovery ([FUSED-CANDIDATE-BUCKET-RECOVERY]).

use std::collections::{BTreeMap, HashSet};

use deslop_index::gate_math::candidate_exists_sorted;

use super::{CopyWeld, Probed, MIN_RECOVERY_MEMBERS, PAIR_ENDPOINTS};
use crate::{
    fingerprint::Fingerprint,
    pair::{CandidatePair, FusedCluster},
};

/// The same-hash groups of a family that could still hold a pair.
pub(super) fn recovery_hash_groups(
    family: &FusedCluster,
    fingerprints: &[Fingerprint],
) -> Vec<Vec<usize>> {
    let mut by_hash: BTreeMap<[u8; 32], Vec<usize>> = BTreeMap::new();
    for &member in &family.members {
        if let Some(fingerprint) = fingerprints.get(member) {
            by_hash.entry(fingerprint.hash).or_default().push(member);
        } else {
            tracing::error!(member, "copy recovery member outside fingerprint corpus");
        }
    }
    by_hash
        .into_values()
        .filter(|members| members.len() >= PAIR_ENDPOINTS)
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

/// Merges the components `member` welded into, with `member` appended,
/// into the first of them; a member that welded nothing starts its own.
fn join_components(components: &mut Vec<Vec<usize>>, joined: &[usize], member: usize) {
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
        .flat_map(|family| recovery_hash_groups(family, fingerprints))
        .fold((0, 0, 0), |(groups, pairs, largest), members| {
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

//! Incremental per-hash-group copy recovery state and split-component planner
//! ([PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY], [LIVE-SCHEDULER-HEAP-STEADY]).

use std::collections::HashSet;

use deslop_index::{recovery_index::CompactRecoveryIndex, DisjointSets};

use crate::pair::CandidatePair;

/// Maximum fraction denominator (`1 / 4 = 25%`) of a hash group that may be
/// unsettled before incremental probing yields to a fresh full group walk.
const INCREMENTAL_UNSETTLED_DENOM: usize = 4;

/// Carried recovery state for one same-hash group across live edits.
#[derive(Debug)]
pub(crate) struct CarriedRecoveryGroup {
    /// Surviving sorted fingerprint indices from the previous pass.
    pub(crate) members: Vec<usize>,
    /// True if any previous member was dropped by remapping.
    pub(crate) had_removals: bool,
    /// Surviving recovered pairs whose both endpoints survived remapping.
    pub(crate) pairs: Vec<CandidatePair>,
    /// Surviving member indices that held a recovered edge to a removed member.
    pub(crate) removed_incident: Vec<usize>,
    /// Compact posting index for large groups (`>= PARALLEL_GROUP_MEMBERS`).
    pub(crate) index: Option<Box<CompactRecoveryIndex>>,
}

/// One hash group's recovery outcome to persist into the next live pass.
#[derive(Debug)]
pub(crate) struct RecordedHashGroup {
    /// Shared 32-byte AST hash of every member in `members`.
    pub(crate) hash: [u8; 32],
    /// Sorted fingerprint indices of this hash group.
    pub(crate) members: Vec<usize>,
    /// Recovered pairs emitted for this hash group.
    pub(crate) pairs: Vec<CandidatePair>,
    /// Compact posting index (kept only for live sessions' large groups).
    pub(crate) index: Option<Box<CompactRecoveryIndex>>,
}

/// Mutable cache bridge letting copy recovery take carried hash groups without
/// cloning their compact posting indices.
pub(crate) trait RecoveryCache {
    /// Whether this pass should capture compact posting indices for large groups.
    fn keep_indexes(&self) -> bool;
    /// Whether this pass has carried state from an earlier live render.
    fn has_carried(&self) -> bool;
    /// Whether fingerprint `index` is settled under the rescue's unsettled set.
    fn is_settled(&self, index: usize) -> bool;
    /// Takes the carried state for a hash group with `hash` matching `members`.
    fn take_group(&mut self, hash: [u8; 32], members: &[usize]) -> Option<CarriedRecoveryGroup>;
}

/// No-op cache for cold/test invocations without carried verdicts.
#[cfg(test)]
pub(crate) struct NoRecoveryCache;

#[cfg(test)]
impl RecoveryCache for NoRecoveryCache {
    fn keep_indexes(&self) -> bool {
        false
    }

    fn has_carried(&self) -> bool {
        false
    }

    fn is_settled(&self, _index: usize) -> bool {
        false
    }

    fn take_group(&mut self, _hash: [u8; 32], _members: &[usize]) -> Option<CarriedRecoveryGroup> {
        None
    }
}

/// Execution plan chosen for one same-hash recovery group.
pub(crate) enum GroupPlan {
    /// Every member is settled and unchanged: reuse pairs and index verbatim.
    ExactReuse {
        /// Carried recovered pairs.
        pairs: Vec<CandidatePair>,
        /// Carried compact index (if any).
        index: Option<Box<CompactRecoveryIndex>>,
    },
    /// Reuse `settled_pairs` and probe only `unsettled` (including any members
    /// of components split by a removed bridge vertex).
    Incremental(IncrementalPlan),
    /// Walk the whole hash group from scratch.
    FullWalk,
}

/// Settled edges, unsettled/split endpoints, and optional cached index for one
/// incremental group update.
pub(crate) struct IncrementalPlan {
    /// Surviving settled recovered pairs whose both endpoints remain settled.
    pub(crate) settled_pairs: Vec<CandidatePair>,
    /// Sorted, deduplicated endpoints that must be probed (changed, added, or
    /// belonging to a component split by a removed/unsettled vertex).
    pub(crate) unsettled: Vec<usize>,
    /// Compact posting index for large groups, when available and usable.
    pub(crate) index: Option<Box<CompactRecoveryIndex>>,
}

/// Decides whether `members` can be reused verbatim, updated incrementally, or
/// must be walked from scratch.
pub(crate) fn plan_group(
    members: &[usize],
    carried: Option<CarriedRecoveryGroup>,
    is_large: bool,
    is_settled: &dyn Fn(usize) -> bool,
) -> GroupPlan {
    let Some(carried) = carried else {
        return GroupPlan::FullWalk;
    };
    if !carried.had_removals
        && carried.members == members
        && members.iter().all(|&member| is_settled(member))
    {
        return GroupPlan::ExactReuse {
            pairs: carried.pairs,
            index: carried.index,
        };
    }
    if is_large && carried.index.is_none() {
        return GroupPlan::FullWalk;
    }
    build_incremental_plan(members, carried, is_settled)
}

/// Partitions `members` against `carried`, keeps valid settled edges, detects
/// any component split caused by removed or unsettled vertices, and prunes any
/// out-of-group entries from `carried.index`.
fn build_incremental_plan(
    members: &[usize],
    carried: CarriedRecoveryGroup,
    is_settled: &dyn Fn(usize) -> bool,
) -> GroupPlan {
    let mut settled = Vec::with_capacity(members.len());
    let mut unsettled = Vec::new();
    for &member in members {
        if carried.members.binary_search(&member).is_ok() && is_settled(member) {
            settled.push(member);
        } else {
            unsettled.push(member);
        }
    }
    let (settled_pairs, mut bridge_candidates) =
        partition_settled_pairs(carried.pairs, &settled, &carried.removed_incident);
    collect_split_members(
        members,
        &settled,
        &settled_pairs,
        &mut bridge_candidates,
        &mut unsettled,
    );
    unsettled.sort_unstable();
    unsettled.dedup();
    if !unsettled.is_empty()
        && unsettled.len().saturating_mul(INCREMENTAL_UNSETTLED_DENOM) >= members.len()
    {
        return GroupPlan::FullWalk;
    }
    let index = prune_index_to_group(carried.index, &carried.members, members);
    GroupPlan::Incremental(IncrementalPlan {
        settled_pairs,
        unsettled,
        index,
    })
}

/// Keeps pairs with both endpoints in `settled` and collects settled endpoints
/// adjacent to any removed or unsettled vertex.
fn partition_settled_pairs(
    pairs: Vec<CandidatePair>,
    settled: &[usize],
    removed_incident: &[usize],
) -> (Vec<CandidatePair>, HashSet<usize>) {
    let mut kept = Vec::with_capacity(pairs.len());
    let mut bridges: HashSet<usize> = removed_incident
        .iter()
        .copied()
        .filter(|member| settled.binary_search(member).is_ok())
        .collect();
    for pair in pairs {
        let left_ok = settled.binary_search(&pair.left).is_ok();
        let right_ok = settled.binary_search(&pair.right).is_ok();
        if left_ok && right_ok {
            kept.push(pair);
        } else if left_ok {
            let _inserted = bridges.insert(pair.left);
        } else if right_ok {
            let _inserted = bridges.insert(pair.right);
        }
    }
    (kept, bridges)
}

/// If `bridge_candidates` span `>= 2` disconnected components of
/// `(members, settled_pairs)`, adds every settled member of those components to
/// `unsettled` so cross-piece welds are rediscovered completely.
fn collect_split_members(
    members: &[usize],
    settled: &[usize],
    settled_pairs: &[CandidatePair],
    bridge_candidates: &mut HashSet<usize>,
    unsettled: &mut Vec<usize>,
) {
    if bridge_candidates.len() < 2 {
        return;
    }
    let mut dsu = DisjointSets::new(members.len());
    for pair in settled_pairs {
        if let (Ok(left), Ok(right)) = (
            members.binary_search(&pair.left),
            members.binary_search(&pair.right),
        ) {
            let _merged = dsu.union(left, right);
        }
    }
    let split_roots: HashSet<usize> = bridge_candidates
        .drain()
        .filter_map(|member| members.binary_search(&member).ok())
        .map(|pos| dsu.find(pos))
        .collect();
    if split_roots.len() < 2 {
        return;
    }
    for &member in settled {
        if let Ok(pos) = members.binary_search(&member) {
            if split_roots.contains(&dsu.find(pos)) {
                unsettled.push(member);
            }
        }
    }
}

/// Drops any entries from `index` whose member left `members` (e.g. when a
/// shape family split across two components without removing the file).
fn prune_index_to_group(
    index: Option<Box<CompactRecoveryIndex>>,
    carried_members: &[usize],
    members: &[usize],
) -> Option<Box<CompactRecoveryIndex>> {
    let index = index?;
    if carried_members
        .iter()
        .all(|member| members.binary_search(member).is_ok())
    {
        return Some(index);
    }
    index
        .remapped(&|fp| members.binary_search(&fp).ok().map(|_| fp))
        .map(Box::new)
}

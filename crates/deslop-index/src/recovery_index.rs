//! Sound witness-tied recovery index and exact component-ordered k-way merge
//! walk ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
//!
//! For any same-hash recovery group, every member is indexed under keys that
//! every content-gate-admissible partner is mathematically required to share
//! (`keys.rs`). Arriving members probe only the posting buckets they hit via a
//! k-way min-heap in global ascending candidate order, dropping any uniform
//! bucket whose component has already welded in `O(1)`, so the emitted
//! `Vec<P>` matches the sequential `connected_hash_pairs` / `first_weld` walk
//! bit-for-bit.

use std::{cmp::Reverse, collections::BinaryHeap};
#[cfg(not(kani))]
use std::{collections::HashMap, hash::BuildHasherDefault};

#[cfg(not(kani))]
use crate::fnv::FnvHasher;
#[cfg(kani)]
use crate::fnv::SmallMap;
use crate::{
    fnv::{sort_small_or_std, SmallSet},
    DisjointSets, PostingBucket,
};

#[cfg(test)]
mod class_split_tests;
mod id_classes;
pub mod incremental;
pub mod keys;
#[cfg(kani)]
mod proofs;
mod summary;
#[cfg(test)]
mod tests;

pub use incremental::CompactRecoveryIndex;
pub use keys::{
    extract_member_keys, extract_member_keys_incremental, GroupSummary, LeafKind, LeafSummary,
    MemberKeys, MemberSummary, RecoveryKey,
};

/// Merges the components `member` welded into, with `member` appended,
/// into the first of them; a member that welded nothing starts its own.
pub fn join_components(components: &mut Vec<Vec<usize>>, joined: &[usize], member: usize) {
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

/// Result of [`walk_indexed_group`], reporting exact emitted pairs and probes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedWalkOutcome<P> {
    /// Welded pairs in exact sequential `connected_hash_pairs` order.
    pub pairs: Vec<P>,
    /// Total gate welds attempted (excluding `existing` skips).
    pub probed: usize,
}

/// Exact posting-table backing map (`SmallMap` under Kani, `FnvMap` in production).
#[cfg(not(kani))]
type KeyTable = HashMap<RecoveryKey, PostingBucket, BuildHasherDefault<FnvHasher>>;
#[cfg(kani)]
type KeyTable = SmallMap<RecoveryKey, PostingBucket>;

/// Which table owns a hit posting bucket (used for post-probe uniform-root refresh).
#[derive(Clone, Copy)]
enum TableKind {
    /// Symmetric posting table.
    Symmetric,
    /// Prefix posting table (`P`).
    Prefix,
    /// Full posting table (`F`).
    Full,
}

/// Immutable posting-bucket view used during one member's k-way merge probe.
struct HitBucket<'a> {
    /// Table that owns this bucket.
    table: TableKind,
    /// Key under which this bucket is stored.
    key: RecoveryKey,
    /// Borrowed posting bucket (members are strictly ascending).
    bucket: &'a PostingBucket,
}

/// Two-table posting store (`symmetric` keys + `prefix`/`full` keys).
#[derive(Default)]
struct RecoveryTables {
    /// Symmetric keys: arriving member probes and inserts into the same table.
    symmetric: KeyTable,
    /// Prefix keys (`P`): arriving member probes `full` and inserts here.
    prefix: KeyTable,
    /// Full keys (`F`): arriving member probes `prefix` and inserts here.
    full: KeyTable,
}

impl RecoveryTables {
    /// Inserts `pos` into all tables for `keys`.
    fn insert(&mut self, pos: usize, keys: &MemberKeys, dsu: &mut DisjointSets) {
        for &key in &keys.symmetric {
            insert_bucket(&mut self.symmetric, key, pos, dsu);
        }
        for &key in &keys.prefix {
            insert_bucket(&mut self.prefix, key, pos, dsu);
        }
        for &key in &keys.full {
            insert_bucket(&mut self.full, key, pos, dsu);
        }
    }

    /// Collects immutable references to every non-empty bucket hit by `keys`.
    fn collect_hits(&self, keys: &MemberKeys) -> Vec<HitBucket<'_>> {
        let mut hits = Vec::new();
        push_table_hits(
            &self.symmetric,
            TableKind::Symmetric,
            &keys.symmetric,
            &mut hits,
        );
        push_table_hits(&self.full, TableKind::Full, &keys.prefix, &mut hits);
        push_table_hits(&self.prefix, TableKind::Prefix, &keys.full, &mut hits);
        hits
    }

    /// Refreshes cached `uniform_root` on every non-dropped non-uniform bucket.
    fn recheck_buckets(&mut self, to_recheck: &[(TableKind, RecoveryKey)], dsu: &mut DisjointSets) {
        for &(table, key) in to_recheck {
            let map = match table {
                TableKind::Symmetric => &mut self.symmetric,
                TableKind::Prefix => &mut self.prefix,
                TableKind::Full => &mut self.full,
            };
            if let Some(bucket) = map.get_mut(&key) {
                let _restored = bucket.recheck_uniform_root(dsu);
            }
        }
    }
}

/// Appends every non-empty bucket matching `keys` in `table` to `hits`.
fn push_table_hits<'a>(
    table: &'a KeyTable,
    kind: TableKind,
    keys: &[RecoveryKey],
    hits: &mut Vec<HitBucket<'a>>,
) {
    for &key in keys {
        if let Some(bucket) = table.get(&key).filter(|b| !b.members().is_empty()) {
            hits.push(HitBucket {
                table: kind,
                key,
                bucket,
            });
        }
    }
}

/// Inserts `pos` into `table[key]`.
#[cfg(not(kani))]
fn insert_bucket(table: &mut KeyTable, key: RecoveryKey, pos: usize, dsu: &mut DisjointSets) {
    table.entry(key).or_default().push(pos, dsu);
}

/// Inserts `pos` into `table[key]` under Kani.
#[cfg(kani)]
fn insert_bucket(table: &mut KeyTable, key: RecoveryKey, pos: usize, dsu: &mut DisjointSets) {
    table.update_or_default(key, |bucket| bucket.push(pos, dsu));
}

/// Walks a recovery group of `member_keys` (indexed `0..n`) in exact
/// `connected_hash_pairs` order, emitting identical pairs to sequential
/// `first_weld` while probing only key-sharing candidates.
pub fn walk_indexed_group<P>(
    member_keys: &[MemberKeys],
    mut existing_edge: impl FnMut(usize, usize) -> bool,
    mut weld: impl FnMut(usize, usize) -> Option<P>,
) -> IndexedWalkOutcome<P> {
    let count = member_keys.len();
    let mut dsu = DisjointSets::new(count);
    let mut tables = RecoveryTables::default();
    let mut comp_order = ComponentSlots::new(count);
    let mut pairs = Vec::new();
    let mut probed = 0_usize;

    for (position, keys) in member_keys.iter().enumerate() {
        if keys.is_unresolved {
            comp_order.add_singleton(position);
            continue;
        }
        let mut outcome = {
            let hits = tables.collect_hits(keys);
            probe_hits_in_ascending_order(
                position,
                &hits,
                &mut dsu,
                &comp_order,
                &mut existing_edge,
                &mut weld,
                &mut probed,
            )
        };
        tables.recheck_buckets(&outcome.recheck, &mut dsu);
        sort_small_or_std(&mut outcome.joined, |(left, _, _), (right, _, _)| {
            left.cmp(right)
        });
        let joined_slots: Vec<(usize, usize)> = outcome
            .joined
            .into_iter()
            .map(|(slot, root, pair)| {
                pairs.push(pair);
                (slot, root)
            })
            .collect();
        comp_order.merge_joined(position, &joined_slots, &mut dsu);
        tables.insert(position, keys, &mut dsu);
    }

    IndexedWalkOutcome { pairs, probed }
}

/// Tracks the exact `components: Vec<Vec<usize>>` slot index of every active
/// union-find root so emitted pairs follow `connected_hash_pairs`'s exact order.
struct ComponentSlots {
    /// Current active slot index (`0..active_count`) for each DSU root.
    root_slot: Vec<usize>,
    /// Active DSU roots in `components` order (`slot -> root`).
    slot_roots: Vec<usize>,
}

impl ComponentSlots {
    /// Creates an empty component slot table for `count` members.
    fn new(count: usize) -> Self {
        Self {
            root_slot: vec![0_usize; count],
            slot_roots: Vec::with_capacity(count),
        }
    }

    /// Returns the current component slot index for `root`.
    fn slot_of(&self, root: usize) -> usize {
        self.root_slot.get(root).copied().unwrap_or(0)
    }

    /// Appends `position` as a new singleton component at the end.
    fn add_singleton(&mut self, position: usize) {
        let slot = self.slot_roots.len();
        self.slot_roots.push(position);
        if let Some(entry) = self.root_slot.get_mut(position) {
            *entry = slot;
        }
    }

    /// Replays `join_components`: merges all `joined` `(slot, root)` entries
    /// (already sorted ascending by `slot`) into the first slot.
    fn merge_joined(&mut self, position: usize, joined: &[(usize, usize)], dsu: &mut DisjointSets) {
        let Some(&(first_slot, first_root)) = joined.first() else {
            self.add_singleton(position);
            return;
        };
        for &(_, root) in joined.iter().skip(1) {
            let _merged = dsu.union(first_root, root);
        }
        let _merged = dsu.union(first_root, position);
        if let Some(entry) = self.slot_roots.get_mut(first_slot) {
            *entry = dsu.find(first_root);
        }
        for &(slot, _) in joined.iter().skip(1).rev() {
            if slot < self.slot_roots.len() {
                let _removed = self.slot_roots.remove(slot);
            }
        }
        for (slot, &root) in self.slot_roots.iter().enumerate() {
            if let Some(entry) = self.root_slot.get_mut(root) {
                *entry = slot;
            }
        }
    }
}

/// Min-heap state for one member's k-way candidate merge.
struct MergeProbe<'a> {
    /// Hit posting buckets.
    hits: &'a [HitBucket<'a>],
    /// Initial `uniform_root` cached per bucket.
    uniform_roots: Vec<Option<usize>>,
    /// Buckets dropped in `O(1)` after their single component welded.
    dropped: Vec<bool>,
    /// Min-heap of `(candidate_member, bucket_idx, elem_idx)`.
    heap: BinaryHeap<Reverse<(usize, usize, usize)>>,
    /// Component roots already welded to the arriving member.
    welded_roots: SmallSet<usize>,
    /// Last candidate visited (for cross-bucket deduplication).
    last_candidate: Option<usize>,
}

impl<'a> MergeProbe<'a> {
    /// Seeds the min-heap with the first member of each hit bucket.
    fn new(hits: &'a [HitBucket<'a>], dsu: &mut DisjointSets) -> Self {
        let uniform_roots: Vec<Option<usize>> = hits
            .iter()
            .map(|hit| hit.bucket.uniform_root(dsu))
            .collect();
        let mut heap = BinaryHeap::with_capacity(hits.len());
        for (bucket_idx, hit) in hits.iter().enumerate() {
            if let Some(&first) = hit.bucket.members().first() {
                heap.push(Reverse((first, bucket_idx, 0)));
            }
        }
        Self {
            hits,
            uniform_roots,
            dropped: vec![false; hits.len()],
            heap,
            welded_roots: SmallSet::default(),
            last_candidate: None,
        }
    }

    /// Pushes the next element from `bucket_idx` into the heap if present.
    fn advance(&mut self, bucket_idx: usize, elem_idx: usize) {
        let next_idx = elem_idx.saturating_add(1);
        if let Some(&next_member) = self
            .hits
            .get(bucket_idx)
            .and_then(|hit| hit.bucket.members().get(next_idx))
        {
            self.heap.push(Reverse((next_member, bucket_idx, next_idx)));
        }
    }

    /// Marks `bucket_idx` as dropped so it is neither advanced nor rechecked.
    fn drop_bucket(&mut self, bucket_idx: usize) {
        if let Some(flag) = self.dropped.get_mut(bucket_idx) {
            *flag = true;
        }
    }

    /// Returns `(table, key)` for every non-dropped, non-uniform bucket.
    fn buckets_to_recheck(&self) -> Vec<(TableKind, RecoveryKey)> {
        self.hits
            .iter()
            .enumerate()
            .filter(|&(idx, _)| {
                !self.dropped.get(idx).copied().unwrap_or(false)
                    && self.uniform_roots.get(idx).copied().flatten().is_none()
            })
            .map(|(_, hit)| (hit.table, hit.key))
            .collect()
    }
}

/// Output of probing one member's hit posting buckets.
struct ProbeResult<P> {
    /// Welded `(component_slot, root, pair)` tuples.
    joined: Vec<(usize, usize, P)>,
    /// Non-dropped, non-uniform buckets whose cached uniform root should be refreshed.
    recheck: Vec<(TableKind, RecoveryKey)>,
}

/// K-way min-heap merge over hit posting buckets, visiting distinct candidates
/// in strictly ascending order and dropping uniform buckets in `O(1)`.
fn probe_hits_in_ascending_order<P>(
    position: usize,
    hits: &[HitBucket<'_>],
    dsu: &mut DisjointSets,
    comp_order: &ComponentSlots,
    existing_edge: &mut impl FnMut(usize, usize) -> bool,
    weld: &mut impl FnMut(usize, usize) -> Option<P>,
    probed: &mut usize,
) -> ProbeResult<P> {
    let mut state = MergeProbe::new(hits, dsu);
    let mut joined = Vec::new();
    while let Some(Reverse((candidate, bucket_idx, elem_idx))) = state.heap.pop() {
        let uniform = state.uniform_roots.get(bucket_idx).copied().flatten();
        if uniform.is_some_and(|root| state.welded_roots.contains(&root)) {
            state.drop_bucket(bucket_idx);
            continue;
        }
        if state.last_candidate == Some(candidate) {
            state.advance(bucket_idx, elem_idx);
            continue;
        }
        state.last_candidate = Some(candidate);
        let root = dsu.find(candidate);
        if state.welded_roots.contains(&root) {
            advance_or_drop(&mut state, bucket_idx, elem_idx, uniform, root);
            continue;
        }
        if !existing_edge(candidate, position) {
            *probed = probed.saturating_add(1);
            if let Some(pair) = weld(candidate, position) {
                let _inserted = state.welded_roots.insert(root);
                joined.push((comp_order.slot_of(root), root, pair));
                if uniform == Some(root) {
                    state.drop_bucket(bucket_idx);
                    continue;
                }
            }
        }
        state.advance(bucket_idx, elem_idx);
    }
    let recheck = state.buckets_to_recheck();
    ProbeResult { joined, recheck }
}

/// Drops a uniform bucket matching `root` in `O(1)`, otherwise advances it.
fn advance_or_drop(
    state: &mut MergeProbe<'_>,
    bucket_idx: usize,
    elem_idx: usize,
    uniform: Option<usize>,
    root: usize,
) {
    if uniform == Some(root) {
        state.drop_bucket(bucket_idx);
    } else {
        state.advance(bucket_idx, elem_idx);
    }
}

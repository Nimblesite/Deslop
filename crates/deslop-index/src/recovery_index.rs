//! Sound witness-tied recovery index and exact component-ordered k-way merge
//! walk ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
//!
//! For any same-hash recovery group, every member is indexed under keys that
//! every content-gate-admissible partner is mathematically required to share
//! (`keys.rs`). Arriving members probe only the posting buckets they hit via a
//! k-way min-heap in global ascending candidate order, dropping any uniform
//! bucket whose component has already welded in `O(1)`, so the emitted
//! `Vec<P>` matches the sequential `connected_hash_pairs` / `first_weld` walk
//! bit-for-bit at a fraction of the probes.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    hash::BuildHasherDefault,
};

#[cfg(not(kani))]
use crate::fnv::FnvHasher;
use crate::{fnv::SmallMap, DisjointSets, PostingBucket};

pub mod keys;
#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod tests;

pub use keys::{
    extract_member_keys, GroupSummary, LeafKind, LeafSummary, MemberKeys, MemberSummary,
    RecoveryKey,
};

/// Result of [`walk_indexed_group`], reporting exact emitted pairs and probes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedWalkOutcome<P> {
    /// Welded pairs in exact sequential `connected_hash_pairs` order.
    pub pairs: Vec<P>,
    /// Total gate welds attempted (excluding `existing` skips).
    pub probed: usize,
}

/// Exact posting-table backing map (uses `SmallMap` under Kani and `FnvMap`
/// in production for large recovery groups).
#[cfg(not(kani))]
type KeyTable = HashMap<RecoveryKey, PostingBucket, BuildHasherDefault<FnvHasher>>;
#[cfg(kani)]
type KeyTable = SmallMap<RecoveryKey, PostingBucket>;

/// Two-table posting store (`symmetric` keys + `prefix`/`full` keys for
/// mixed-multiline positional agreement).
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

    /// Collects mutable references to every non-empty bucket hit by `keys`,
    /// deduplicating keys per table so no bucket is visited twice.
    fn collect_hits<'a>(&'a mut self, keys: &MemberKeys) -> Vec<BucketRef<'a>> {
        let mut hits = Vec::new();
        for &key in &keys.symmetric {
            if let Some(bucket) = get_bucket(&mut self.symmetric, &key) {
                if !bucket.members().is_empty() {
                    hits.push(BucketRef { bucket });
                }
            }
        }
        for &key in &keys.prefix {
            if let Some(bucket) = get_bucket(&mut self.full, &key) {
                if !bucket.members().is_empty() {
                    hits.push(BucketRef { bucket });
                }
            }
        }
        for &key in &keys.full {
            if let Some(bucket) = get_bucket(&mut self.prefix, &key) {
                if !bucket.members().is_empty() {
                    hits.push(BucketRef { bucket });
                }
            }
        }
        hits
    }
}

/// Borrowed posting bucket participating in one member's k-way merge probe.
struct BucketRef<'a> {
    /// Underlying posting bucket (members are strictly ascending).
    bucket: &'a mut PostingBucket,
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

/// Looks up `table[key]` mutably.
#[cfg(not(kani))]
fn get_bucket<'a>(table: &'a mut KeyTable, key: &RecoveryKey) -> Option<&'a mut PostingBucket> {
    table.get_mut(key)
}

/// Looks up `table[key]` mutably under Kani.
#[cfg(kani)]
fn get_bucket<'a>(table: &'a mut KeyTable, key: &RecoveryKey) -> Option<&'a mut PostingBucket> {
    table.get_mut(key)
}

/// Walks a recovery group of `member_keys` (indexed `0..n`) in exact
/// `connected_hash_pairs` order, emitting identical pairs to sequential
/// `first_weld` while probing only key-sharing candidates.
///
/// - `existing_edge(earlier_pos, current_pos)` returns `true` when the pair is
///   already a candidate and must be skipped without calling `weld`.
/// - `weld(earlier_pos, current_pos)` asks the content gate whether the pair
///   welds and returns `Some(pair)` when admitted.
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
        let mut hits = tables.collect_hits(keys);
        let mut joined = probe_hits_in_ascending_order(
            position,
            &mut hits,
            &mut dsu,
            &comp_order,
            &mut existing_edge,
            &mut weld,
            &mut probed,
        );
        crate::fnv::sort_small_or_std(&mut joined, |(left, _, _), (right, _, _)| left.cmp(right));
        let mut joined_slots = Vec::with_capacity(joined.len());
        for (slot, root, pair) in joined {
            pairs.push(pair);
            joined_slots.push((slot, root));
        }
        comp_order.merge_joined(position, &joined_slots, &mut dsu);
        tables.insert(position, keys, &mut dsu);
    }

    IndexedWalkOutcome { pairs, probed }
}

/// Tracks the exact `components: Vec<Vec<usize>>` slot index of every active
/// union-find root so emitted pairs follow `connected_hash_pairs`'s exact
/// component order (merge into first joined slot, drop the rest).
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
    /// (already sorted ascending by `slot`) into the first slot and removes
    /// the remaining slots from `slot_roots`, keeping relative order intact.
    fn merge_joined(
        &mut self,
        position: usize,
        joined: &[(usize, usize)],
        dsu: &mut DisjointSets,
    ) {
        let Some(&(_, first_root)) = joined.first() else {
            self.add_singleton(position);
            return;
        };
        for &(_, root) in joined.iter().skip(1) {
            let _merged = dsu.union(first_root, root);
        }
        let _merged = dsu.union(first_root, position);
        let surviving_root = dsu.find(first_root);
        let first_slot = joined.first().map_or(0, |&(slot, _)| slot);
        if let Some(entry) = self.slot_roots.get_mut(first_slot) {
            *entry = surviving_root;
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

/// K-way min-heap merge over hit posting buckets, visiting distinct candidates
/// in strictly ascending order and dropping uniform buckets in `O(1)` once
/// their single component has welded.
fn probe_hits_in_ascending_order<P>(
    position: usize,
    hits: &mut [BucketRef<'_>],
    dsu: &mut DisjointSets,
    comp_order: &ComponentSlots,
    existing_edge: &mut impl FnMut(usize, usize) -> bool,
    weld: &mut impl FnMut(usize, usize) -> Option<P>,
    probed: &mut usize,
) -> Vec<(usize, usize, P)> {
    let mut uniform_roots: Vec<Option<usize>> = hits
        .iter()
        .map(|hit| hit.bucket.uniform_root(dsu))
        .collect();
    let mut dropped = vec![false; hits.len()];
    let mut heap: BinaryHeap<Reverse<(usize, usize, usize)>> = BinaryHeap::with_capacity(hits.len());
    for (bucket_idx, hit) in hits.iter().enumerate() {
        if let Some(&first) = hit.bucket.members().first() {
            heap.push(Reverse((first, bucket_idx, 0)));
        }
    }

    let mut welded_roots = crate::fnv::SmallSet::default();
    let mut joined: Vec<(usize, usize, P)> = Vec::new();
    let mut last_candidate: Option<usize> = None;

    while let Some(Reverse((candidate, bucket_idx, elem_idx))) = heap.pop() {
        let bucket_uniform = uniform_roots.get(bucket_idx).copied().flatten();
        if bucket_uniform.is_some_and(|root| welded_roots.contains(&root)) {
            if let Some(flag) = dropped.get_mut(bucket_idx) {
                *flag = true;
            }
            continue;
        }
        let next_idx = elem_idx.saturating_add(1);
        let push_next = |heap: &mut BinaryHeap<Reverse<(usize, usize, usize)>>,
                         hits: &[BucketRef<'_>]| {
            if let Some(&next_member) = hits
                .get(bucket_idx)
                .and_then(|hit| hit.bucket.members().get(next_idx))
            {
                heap.push(Reverse((next_member, bucket_idx, next_idx)));
            }
        };

        if last_candidate == Some(candidate) {
            push_next(&mut heap, hits);
            continue;
        }
        last_candidate = Some(candidate);

        let root = dsu.find(candidate);
        if welded_roots.contains(&root) {
            if bucket_uniform == Some(root) {
                if let Some(flag) = dropped.get_mut(bucket_idx) {
                    *flag = true;
                }
            } else {
                push_next(&mut heap, hits);
            }
            continue;
        }

        if !existing_edge(candidate, position) {
            *probed = probed.saturating_add(1);
            if let Some(pair) = weld(candidate, position) {
                let _inserted = welded_roots.insert(root);
                joined.push((comp_order.slot_of(root), root, pair));
                if bucket_uniform == Some(root) {
                    if let Some(flag) = dropped.get_mut(bucket_idx) {
                        *flag = true;
                    }
                    continue;
                }
            }
        }
        push_next(&mut heap, hits);
    }

    for (bucket_idx, hit) in hits.iter_mut().enumerate() {
        let was_dropped = dropped.get(bucket_idx).copied().unwrap_or(false);
        let was_uniform = uniform_roots
            .get_mut(bucket_idx)
            .and_then(|slot| *slot)
            .is_some();
        if !was_dropped && !was_uniform {
            let _restored = hit.bucket.recheck_uniform_root(dsu);
        }
    }
    joined
}

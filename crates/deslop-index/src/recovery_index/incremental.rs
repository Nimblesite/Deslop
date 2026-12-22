//! Flat CSR incremental posting index for large same-hash recovery groups
//! ([PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY], [LIVE-SCHEDULER-HEAP-STEADY]).
//!
//! Stores 64-bit deterministic key digests in three contiguous arrays per table
//! (`keys`, `offsets`, `postings`) — zero `HashMap` overhead, zero per-bucket
//! heap allocations, zero allocator nanozone fragmentation, and instant kernel
//! page release on drop or remap.

use std::{cmp::Reverse, collections::BinaryHeap};

#[path = "flat_table.rs"]
mod flat_table;
use flat_table::FlatTable;

use super::{
    keys::{MemberKeys, RecoveryKey},
    summary::{mix_u64, GroupSummary, FNV_OFFSET},
    IndexedWalkOutcome,
};
use crate::{fnv::SmallSet, DisjointSets};

/// Cached recovery index for one large same-hash group across live edits.
#[derive(Debug)]
pub struct CompactRecoveryIndex {
    /// Group-wide frontier summary under which every stored posting was filed.
    summary: GroupSummary,
    /// Symmetric key postings.
    symmetric: FlatTable,
    /// Prefix key postings (`P`).
    prefix: FlatTable,
    /// Full key postings (`F`).
    full: FlatTable,
}

impl CompactRecoveryIndex {
    /// Builds a compact CSR index from a full group walk's `members` and `keys`.
    /// Returns `None` if any index overflows `u32` or exceeds `max_bytes`.
    #[must_use]
    pub fn from_group(
        members: &[usize],
        summary: GroupSummary,
        member_keys: &[MemberKeys],
        max_bytes: usize,
    ) -> Option<Self> {
        let (mut sym, mut pre, mut full) = (Vec::new(), Vec::new(), Vec::new());
        let max_postings = max_bytes
            .checked_div(std::mem::size_of::<u32>())
            .unwrap_or(0);
        for (&fp_idx, keys) in members.iter().zip(member_keys) {
            if keys.is_unresolved {
                continue;
            }
            let packed = u32::try_from(fp_idx).ok()?;
            push_key_pairs(&mut sym, &keys.symmetric, packed);
            push_key_pairs(&mut pre, &keys.prefix, packed);
            push_key_pairs(&mut full, &keys.full, packed);
            let total = sym
                .len()
                .saturating_add(pre.len())
                .saturating_add(full.len());
            if total > max_postings {
                return None;
            }
        }
        let built = Self {
            summary,
            symmetric: FlatTable::from_pairs(sym)?,
            prefix: FlatTable::from_pairs(pre)?,
            full: FlatTable::from_pairs(full)?,
        };
        (built.heap_bytes() <= max_bytes).then_some(built)
    }

    /// Heap bytes occupied by this index's posting tables.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.symmetric
            .heap_bytes()
            .saturating_add(self.prefix.heap_bytes())
            .saturating_add(self.full.heap_bytes())
    }

    /// The cached [`GroupSummary`] for compatibility checks and key extraction.
    #[must_use]
    pub const fn summary(&self) -> &GroupSummary {
        &self.summary
    }

    /// Re-indexes every stored posting by `remap`, dropping removed members
    /// and empty keys ([LIVE-SCHEDULER-HEAP-STEADY]).
    #[must_use]
    pub fn remapped(self, remap: &dyn Fn(usize) -> Option<usize>) -> Option<Self> {
        Some(Self {
            summary: self.summary,
            symmetric: self.symmetric.remapped(remap)?,
            prefix: self.prefix.remapped(remap)?,
            full: self.full.remapped(remap)?,
        })
    }

    /// Probes every `(fp_idx, keys)` in `unsettled` against the settled
    /// postings (plus earlier unsettled members in this batch), skipping
    /// already-connected components in `settled_pairs` and existing edges,
    /// then merges all unsettled members into `self` in one linear pass.
    pub fn probe_and_insert<P>(
        &mut self,
        members: &[usize],
        settled_pairs: &[(usize, usize)],
        unsettled: &[(usize, MemberKeys)],
        mut existing_edge: impl FnMut(usize, usize) -> bool,
        mut weld: impl FnMut(usize, usize) -> Option<P>,
    ) -> IndexedWalkOutcome<P> {
        let mut dsu = seed_dsu(members, settled_pairs);
        let mut pairs = Vec::new();
        let mut probed = 0_usize;
        let (mut add_sym, mut add_pre, mut add_full) = (Vec::new(), Vec::new(), Vec::new());
        let mut prior_unsettled: Vec<(usize, &MemberKeys)> = Vec::with_capacity(unsettled.len());
        for (u_fp, u_keys) in unsettled {
            if u_keys.is_unresolved {
                continue;
            }
            let Ok(u_pos) = members.binary_search(u_fp) else {
                continue;
            };
            let target = ProbeTarget {
                fp: *u_fp,
                pos: u_pos,
                keys: u_keys,
                members,
                prior_unsettled: &prior_unsettled,
            };
            let joined = self.probe_one(
                &target,
                &mut dsu,
                &mut existing_edge,
                &mut weld,
                &mut probed,
            );
            for (root, pair) in joined {
                let _merged = dsu.union(u_pos, root);
                pairs.push(pair);
            }
            if let Ok(packed) = u32::try_from(*u_fp) {
                push_key_pairs(&mut add_sym, &u_keys.symmetric, packed);
                push_key_pairs(&mut add_pre, &u_keys.prefix, packed);
                push_key_pairs(&mut add_full, &u_keys.full, packed);
            }
            prior_unsettled.push((*u_fp, u_keys));
        }
        self.symmetric.merge_batch(add_sym);
        self.prefix.merge_batch(add_pre);
        self.full.merge_batch(add_full);
        IndexedWalkOutcome { pairs, probed }
    }

    /// Probes one arriving member `target` across all hit settled buckets plus
    /// any earlier unsettled members in the same edit batch.
    fn probe_one<P>(
        &self,
        target: &ProbeTarget<'_>,
        dsu: &mut DisjointSets,
        existing_edge: &mut impl FnMut(usize, usize) -> bool,
        weld: &mut impl FnMut(usize, usize) -> Option<P>,
        probed: &mut usize,
    ) -> Vec<(usize, P)> {
        let mut hits = self.collect_hits(target.keys);
        let batch_hits = collect_batch_hits(target.keys, target.prior_unsettled);
        if !batch_hits.is_empty() {
            hits.push(batch_hits.as_slice());
        }
        let mut heap = seed_heap(&hits);
        let mut welded_roots = SmallSet::default();
        let u_root = dsu.find(target.pos);
        let mut last_candidate: Option<u32> = None;
        let mut joined = Vec::new();
        while let Some(Reverse((cand_u32, bucket_idx, elem_idx))) = heap.pop() {
            advance_heap(&hits, bucket_idx, elem_idx, &mut heap);
            if last_candidate == Some(cand_u32) {
                continue;
            }
            last_candidate = Some(cand_u32);
            let cand_fp = usize::try_from(cand_u32).unwrap_or(usize::MAX);
            if cand_fp == target.fp {
                continue;
            }
            let Ok(cand_pos) = target.members.binary_search(&cand_fp) else {
                continue;
            };
            let root = dsu.find(cand_pos);
            if root == u_root || welded_roots.contains(&root) {
                continue;
            }
            let (lo, hi) = ordered(cand_fp, target.fp);
            if existing_edge(lo, hi) {
                continue;
            }
            *probed = probed.saturating_add(1);
            if let Some(pair) = weld(lo, hi) {
                let _inserted = welded_roots.insert(root);
                joined.push((root, pair));
            }
        }
        joined
    }

    /// Collects borrowed slices of every non-empty bucket hit by `u_keys`.
    fn collect_hits(&self, u_keys: &MemberKeys) -> Vec<&[u32]> {
        let mut hits = Vec::new();
        collect_table_hits(&self.symmetric, &u_keys.symmetric, &mut hits);
        collect_table_hits(&self.full, &u_keys.prefix, &mut hits);
        collect_table_hits(&self.prefix, &u_keys.full, &mut hits);
        hits
    }
}

/// Target member and group context passed to [`CompactRecoveryIndex::probe_one`].
struct ProbeTarget<'a> {
    /// Corpus fingerprint index of the arriving member.
    fp: usize,
    /// Local position of `fp` inside `members`.
    pos: usize,
    /// Extracted incremental keys for `fp`.
    keys: &'a MemberKeys,
    /// Sorted corpus fingerprint indices of the full hash group.
    members: &'a [usize],
    /// Earlier unsettled members processed in this same edit batch.
    prior_unsettled: &'a [(usize, &'a MemberKeys)],
}

/// Collects sorted `u32` candidates from earlier unsettled members sharing any
/// sound key with `keys`.
fn collect_batch_hits(keys: &MemberKeys, prior: &[(usize, &MemberKeys)]) -> Vec<u32> {
    let mut hits = Vec::new();
    for &(other_fp, other_keys) in prior {
        if keys_intersect(keys, other_keys) {
            if let Ok(packed) = u32::try_from(other_fp) {
                hits.push(packed);
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    hits
}

/// True when two sorted [`MemberKeys`] intersect across `symmetric`,
/// `prefix -> full`, or `full -> prefix`.
fn keys_intersect(left: &MemberKeys, right: &MemberKeys) -> bool {
    let overlaps = |lhs: &[RecoveryKey], rhs: &[RecoveryKey]| {
        lhs.iter().any(|key| rhs.binary_search(key).is_ok())
    };
    overlaps(&left.symmetric, &right.symmetric)
        || overlaps(&left.prefix, &right.full)
        || overlaps(&left.full, &right.prefix)
}

/// Appends `(key_digest(key), packed)` for every key in `keys`.
fn push_key_pairs(out: &mut Vec<(u64, u32)>, keys: &[RecoveryKey], packed: u32) {
    out.extend(keys.iter().map(|key| (key_digest(key), packed)));
}

/// Seeds a [`DisjointSets`] over `members` with all surviving `settled_pairs`.
fn seed_dsu(members: &[usize], settled_pairs: &[(usize, usize)]) -> DisjointSets {
    let mut dsu = DisjointSets::new(members.len());
    for &(left, right) in settled_pairs {
        if let (Ok(left_pos), Ok(right_pos)) =
            (members.binary_search(&left), members.binary_search(&right))
        {
            let _merged = dsu.union(left_pos, right_pos);
        }
    }
    dsu
}

/// Orders two indices as `(min, max)`.
const fn ordered(left: usize, right: usize) -> (usize, usize) {
    if left < right {
        (left, right)
    } else {
        (right, left)
    }
}

/// Seeds a k-way min-heap with the first member of every hit bucket.
fn seed_heap(hits: &[&[u32]]) -> BinaryHeap<Reverse<(u32, usize, usize)>> {
    let mut heap = BinaryHeap::with_capacity(hits.len());
    for (bucket_idx, bucket) in hits.iter().enumerate() {
        if let Some(&first) = bucket.first() {
            heap.push(Reverse((first, bucket_idx, 0)));
        }
    }
    heap
}

/// Pushes the next element of `hits[bucket_idx]` into `heap` if present.
fn advance_heap(
    hits: &[&[u32]],
    bucket_idx: usize,
    elem_idx: usize,
    heap: &mut BinaryHeap<Reverse<(u32, usize, usize)>>,
) {
    let next = elem_idx.saturating_add(1);
    if let Some(&member) = hits.get(bucket_idx).and_then(|bucket| bucket.get(next)) {
        heap.push(Reverse((member, bucket_idx, next)));
    }
}

/// Appends every non-empty bucket matching `keys` in `table` to `hits`.
fn collect_table_hits<'a>(table: &'a FlatTable, keys: &[RecoveryKey], hits: &mut Vec<&'a [u32]>) {
    for key in keys {
        let bucket = table.get(key_digest(key));
        if !bucket.is_empty() {
            hits.push(bucket);
        }
    }
}

/// Deterministic 64-bit FNV-1a digest of a [`RecoveryKey`].
#[must_use]
pub(super) fn key_digest(key: &RecoveryKey) -> u64 {
    match *key {
        RecoveryKey::ExactFrontier(h) => mix_words(&[1, h]),
        RecoveryKey::EmptyAuthored => mix_words(&[2]),
        RecoveryKey::CrossLengthAuthored(h) => mix_words(&[3, h]),
        RecoveryKey::UncarriedMajority(len) => {
            mix_words(&[4, u64::try_from(len).unwrap_or(u64::MAX)])
        }
        RecoveryKey::CarriedExact(h) => mix_words(&[5, h]),
        RecoveryKey::CarriedShingle(h) => mix_words(&[6, h]),
        RecoveryKey::PosKey { pos, digest } => mix_words(&[7, u64::from(pos), digest]),
        RecoveryKey::PosLiteralShingle { pos, shingle } => mix_words(&[8, u64::from(pos), shingle]),
        RecoveryKey::RepeatId { first, second } => {
            mix_words(&[9, u64::from(first), u64::from(second)])
        }
        RecoveryKey::EchoPair { id_pos, lit_pos } => {
            mix_words(&[10, u64::from(id_pos), u64::from(lit_pos)])
        }
        RecoveryKey::SiblingBoundary {
            first,
            second,
            len_diff,
            side,
            byte,
        } => mix_words(&[
            11,
            u64::from(first),
            u64::from(second),
            u64::from_le_bytes(len_diff.to_le_bytes()),
            u64::from(side),
            u64::from(byte),
        ]),
        RecoveryKey::ClassSplit { bit, anchor } => mix_words(&[12, u64::from(bit), anchor]),
        RecoveryKey::HalfIdCorroborated {
            pos,
            digest,
            kind,
            first,
            second,
            len_diff,
            side,
            byte,
        } => mix_words(&[
            13,
            u64::from(pos),
            digest,
            u64::from(kind),
            u64::from(first),
            u64::from(second),
            u64::from_le_bytes(len_diff.to_le_bytes()),
            u64::from(side),
            u64::from(byte),
        ]),
    }
}

/// Folds `words` into one FNV-1a 64-bit digest.
fn mix_words(words: &[u64]) -> u64 {
    words
        .iter()
        .fold(FNV_OFFSET, |state, &word| mix_u64(state, word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recovery_index::{
        extract_member_keys, extract_member_keys_incremental, LeafKind, LeafSummary, MemberSummary,
    };

    fn leaf(kind: LeafKind, key: u64, bytes: &'static [u8]) -> LeafSummary<'static> {
        LeafSummary {
            kind,
            key,
            literal_group: None,
            bytes,
            is_multiline_literal: false,
            shingles: &[],
        }
    }

    fn summary_of(id_a: u64, id_b: u64, lit: u64) -> MemberSummary<'static> {
        MemberSummary {
            leaves: Some(vec![
                leaf(LeafKind::Identifier, id_a, b"alpha"),
                leaf(LeafKind::Identifier, id_b, b"beta"),
                leaf(LeafKind::Literal, lit, b"const"),
            ]),
            carries_endpoint: false,
            carried_text_hash: None,
            carried_shingles: &[],
        }
    }

    #[test]
    fn compact_index_remaps_probes_novel_id_class_and_respects_budget() -> Result<(), &'static str>
    {
        let settled_summaries = [
            summary_of(1, 2, 10),
            summary_of(1, 2, 10),
            summary_of(1, 2, 10),
            summary_of(3, 4, 10),
        ];
        let group = GroupSummary::build(&settled_summaries);
        let keys: Vec<MemberKeys> = settled_summaries
            .iter()
            .map(|summary| extract_member_keys(summary, &group, 0.70))
            .collect();
        let initial_members = [10_usize, 20, 30, 40];
        assert!(CompactRecoveryIndex::from_group(
            &initial_members,
            GroupSummary::build(&settled_summaries),
            &keys,
            16
        )
        .is_none());

        let index = CompactRecoveryIndex::from_group(&initial_members, group, &keys, 64 * 1024)
            .ok_or("compact index fits budget")?;
        assert!(index.heap_bytes() > 0);

        // Drop member 20 and shift remaining indices by +100.
        let mut remapped = index
            .remapped(&|fp| (fp != 20).then(|| fp.saturating_add(100)))
            .ok_or("remap succeeds")?;

        // Arriving member with a novel identifier vector sharing anchor (1, _)
        // must still be compatible and hit settled member 110.
        let novel = summary_of(1, 99, 10);
        assert!(remapped.summary().compatible_with(&novel));
        let novel_keys = extract_member_keys_incremental(&novel, remapped.summary(), 0.70);
        let members = [110_usize, 130, 140, 200];
        let outcome = remapped.probe_and_insert(
            &members,
            &[(110, 130)],
            &[(200, novel_keys)],
            |_, _| false,
            |left, right| (left == 110 && right == 200).then_some((left, right)),
        );
        assert_eq!(outcome.pairs, vec![(110, 200)]);
        assert!(outcome.probed >= 1);

        // Incompatible frontier length forces fallback (`compatible_with == false`).
        let wrong_len = MemberSummary {
            leaves: Some(vec![leaf(LeafKind::Identifier, 1, b"x")]),
            carries_endpoint: false,
            carried_text_hash: None,
            carried_shingles: &[],
        };
        assert!(!remapped.summary().compatible_with(&wrong_len));
        Ok(())
    }
}

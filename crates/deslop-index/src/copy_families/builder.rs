//! Shared two-table (`P` + `F`) rarest-first prefix index and O(1)-merge flat
//! slot-ordered family builder ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT]).
//!
//! One [`TwoTableIndex`] serves both [`super::edited_copy_families_sorted`]
//! and [`super::some_pair_copied_sorted`]: each seen member is stored in
//! `prefix_postings` (`P`) under its own rarest `n - ceil(3n/4) + 1` elements
//! and in `full_postings` (`F`) under all its elements.

use std::{hash::Hash, ops::ControlFlow};

use super::{
    eligible, mostly_shared_sorted, rarest_prefix, CopyFamiliesOutcome, PairCopyOutcome,
    MIN_FAMILY_ROWS,
};
use crate::{
    fnv::{sort_small_or_std, SmallMap, SmallSet},
    inline_vec::InlineVec,
    DisjointSets, PostingBucket,
};

/// Sentinel value marking the end of a family linked list or an empty slot.
const NONE_IDX: u32 = u32::MAX;
/// Inline capacity for flat `u32` family indices (`8 * 4 + 8 = 40` bytes).
const INLINE_U32_CAP: usize = 8;
/// Inline capacity for `(slot, root)` sort buffers (`4 * 16 + 8 = 72` bytes).
const INLINE_SLOT_PAIR_CAP: usize = 4;

/// Shared two-table (`P` + `F`) inverted index over `PostingBucket`s.
pub(super) struct TwoTableIndex<'a, T> {
    /// First index seen for each distinct eligible set.
    exact_first: SmallMap<&'a [T], usize>,
    /// Prefix postings (`P`): each member stored under its own rarest prefix.
    prefix_postings: SmallMap<T, PostingBucket>,
    /// Full postings (`F`): each member stored under every element.
    full_postings: SmallMap<T, PostingBucket>,
    /// Total [`mostly_shared_sorted`] comparisons executed.
    comparisons: usize,
}

impl<'a, T: Ord + Hash + Copy> TwoTableIndex<'a, T> {
    /// Creates an empty two-table index.
    pub(super) fn new() -> Self {
        Self {
            exact_first: SmallMap::default(),
            prefix_postings: SmallMap::default(),
            full_postings: SmallMap::default(),
            comparisons: 0,
        }
    }

    /// Returns the first earlier member with identical slice `set`, if any.
    fn exact_twin(&self, set: &'a [T]) -> Option<usize> {
        self.exact_first.get(&set).copied()
    }

    /// Records `position` as the first representative of `set` and inserts it
    /// into both `prefix_postings` (`P`) and `full_postings` (`F`).
    fn insert(&mut self, position: usize, set: &'a [T], prefix: &[T], dsu: &mut DisjointSets) {
        self.exact_first.insert(set, position);
        for &elem in prefix {
            self.prefix_postings
                .update_or_default(elem, |bucket| bucket.push(position, dsu));
        }
        for &elem in set {
            self.full_postings
                .update_or_default(elem, |bucket| bucket.push(position, dsu));
        }
    }

    /// Probes `prefix -> F` (`|v| >= |p|`) and `all -> P` (`|v| < |p|`),
    /// invoking `visit` on each candidate bucket until `ControlFlow::Break`.
    fn probe_both<F>(&mut self, set: &'a [T], prefix: &[T], mut visit: F) -> ControlFlow<()>
    where
        F: FnMut(&mut PostingBucket, &mut usize) -> ControlFlow<()>,
    {
        for &elem in prefix {
            if let Some(bucket) = self.full_postings.get_mut(&elem) {
                visit(bucket, &mut self.comparisons)?;
            }
        }
        for &elem in set {
            if let Some(bucket) = self.prefix_postings.get_mut(&elem) {
                visit(bucket, &mut self.comparisons)?;
            }
        }
        ControlFlow::Continue(())
    }
}

/// Allocates a flat `u32` inline-first buffer filled with `fill` of length `count`.
fn flat_u32(count: usize, fill: u32) -> InlineVec<u32, INLINE_U32_CAP> {
    if count <= INLINE_U32_CAP {
        InlineVec::from_array([fill; INLINE_U32_CAP], count)
    } else {
        flat_u32_heap(count, fill)
    }
}

/// Heap fallback for [`flat_u32`] when `count > INLINE_U32_CAP`.
#[cfg(not(kani))]
fn flat_u32_heap(count: usize, fill: u32) -> InlineVec<u32, INLINE_U32_CAP> {
    InlineVec::from_vec(vec![fill; count])
}

/// Under Kani, exceeding [`INLINE_U32_CAP`] fails verification.
#[cfg(kani)]
fn flat_u32_heap(_count: usize, fill: u32) -> InlineVec<u32, INLINE_U32_CAP> {
    InlineVec::overflow_in_kani([fill; INLINE_U32_CAP])
}

/// Flat O(1)-merge slot-ordered family store: each active slot holds a singly-linked
/// list of member positions so family merges splice in O(1) with zero per-family `Vec`s.
struct FamilySlots {
    /// Next member in the same family, or [`NONE_IDX`] at the tail.
    next_member: InlineVec<u32, INLINE_U32_CAP>,
    /// Head member of each active slot, or [`NONE_IDX`] once consumed by a merge.
    slot_head: InlineVec<u32, INLINE_U32_CAP>,
    /// Tail member of each active slot.
    slot_tail: InlineVec<u32, INLINE_U32_CAP>,
    /// Member count of each active slot.
    slot_len: InlineVec<u32, INLINE_U32_CAP>,
    /// Active slot index currently owned by each union-find root.
    root_slot: InlineVec<u32, INLINE_U32_CAP>,
}

impl FamilySlots {
    /// Creates an empty slot store sized for `count` members.
    fn new(count: usize) -> Self {
        Self {
            next_member: flat_u32(count, NONE_IDX),
            slot_head: InlineVec::from_array([NONE_IDX; INLINE_U32_CAP], 0),
            slot_tail: InlineVec::from_array([NONE_IDX; INLINE_U32_CAP], 0),
            slot_len: InlineVec::from_array([0_u32; INLINE_U32_CAP], 0),
            root_slot: flat_u32(count, 0),
        }
    }

    /// Merges `joined_roots` in their current active-slot order, appends
    /// `position`, and places the merged family at the end of the slot list.
    fn merge_into_end(&mut self, position: usize, joined_roots: &[usize], dsu: &mut DisjointSets) {
        let mut slots = InlineVec::from_array([(0_usize, 0_usize); INLINE_SLOT_PAIR_CAP], 0);
        for &root in joined_roots {
            if let Some(slot) = self
                .root_slot
                .as_slice()
                .get(root)
                .and_then(|&val| usize::try_from(val).ok())
            {
                slots.push((slot, root));
            }
        }
        sort_small_or_std(slots.as_mut_slice(), |(left, _), (right, _)| {
            left.cmp(right)
        });

        let pos_u32 = u32::try_from(position).unwrap_or(NONE_IDX);
        let (mut head, mut tail, mut len) = (NONE_IDX, NONE_IDX, 0_u32);
        for &(slot, root) in slots.as_slice() {
            let slot_h = self
                .slot_head
                .as_slice()
                .get(slot)
                .copied()
                .unwrap_or(NONE_IDX);
            if slot_h != NONE_IDX {
                let slot_t = self
                    .slot_tail
                    .as_slice()
                    .get(slot)
                    .copied()
                    .unwrap_or(NONE_IDX);
                let slot_n = self.slot_len.as_slice().get(slot).copied().unwrap_or(0);
                if let Some(entry) = self.slot_head.as_mut_slice().get_mut(slot) {
                    *entry = NONE_IDX;
                }
                if head == NONE_IDX {
                    head = slot_h;
                } else if let Some(link) = usize::try_from(tail)
                    .ok()
                    .and_then(|idx| self.next_member.as_mut_slice().get_mut(idx))
                {
                    *link = slot_h;
                }
                tail = slot_t;
                len = len.saturating_add(slot_n);
            }
            let _merged = dsu.union(root, position);
        }
        if head == NONE_IDX {
            head = pos_u32;
        } else if let Some(link) = usize::try_from(tail)
            .ok()
            .and_then(|idx| self.next_member.as_mut_slice().get_mut(idx))
        {
            *link = pos_u32;
        }
        tail = pos_u32;
        len = len.saturating_add(1);

        let new_slot = u32::try_from(self.slot_head.len()).unwrap_or(NONE_IDX);
        self.slot_head.push(head);
        self.slot_tail.push(tail);
        self.slot_len.push(len);
        let final_root = dsu.find(position);
        if let Some(slot) = self.root_slot.as_mut_slice().get_mut(final_root) {
            *slot = new_slot;
        }
    }

    /// Materialises every surviving family of size `>= MIN_FAMILY_ROWS` in slot order.
    fn into_families(self) -> Vec<Vec<usize>> {
        let heads = self.slot_head.as_slice();
        let lens = self.slot_len.as_slice();
        let nexts = self.next_member.as_slice();
        let mut families = Vec::new();
        for (slot, &head) in heads.iter().enumerate() {
            let count = lens
                .get(slot)
                .and_then(|&val| usize::try_from(val).ok())
                .unwrap_or(0);
            if head == NONE_IDX || count < MIN_FAMILY_ROWS {
                continue;
            }
            let mut family = Vec::with_capacity(count);
            let mut cursor = head;
            while cursor != NONE_IDX {
                let Ok(member) = usize::try_from(cursor) else {
                    break;
                };
                family.push(member);
                cursor = nexts.get(member).copied().unwrap_or(NONE_IDX);
            }
            families.push(family);
        }
        families
    }
}

/// Runs [`super::edited_copy_families_sorted`] over `sets` using [`TwoTableIndex`].
pub(super) fn build_families<T: Ord + Hash + Copy>(
    sets: &[&[T]],
    frequencies: &SmallMap<T, usize>,
) -> CopyFamiliesOutcome {
    let mut index = TwoTableIndex::new();
    let mut dsu = DisjointSets::new(sets.len());
    let mut slots = FamilySlots::new(sets.len());

    for (position, &set) in sets.iter().enumerate() {
        let Some(row) = eligible(set) else {
            continue;
        };
        if let Some(twin) = index.exact_twin(row.all) {
            let root = dsu.find(twin);
            slots.merge_into_end(position, &[root], &mut dsu);
            continue;
        }
        let prefix = rarest_prefix(&row, frequencies);
        let joined = probe_joined_roots(&mut index, row.all, &prefix, sets, &mut dsu);
        slots.merge_into_end(position, joined.as_slice(), &mut dsu);
        index.insert(position, row.all, &prefix, &mut dsu);
    }

    CopyFamiliesOutcome {
        families: slots.into_families(),
        comparisons: index.comparisons,
    }
}

/// Runs [`super::some_pair_copied_sorted`] over `sets` using the same [`TwoTableIndex`].
pub(super) fn find_any_copied_pair<T: Ord + Hash + Copy, G: Eq>(
    sets: &[&[T]],
    frequencies: &SmallMap<T, usize>,
    group_of: Option<&dyn Fn(usize) -> G>,
) -> PairCopyOutcome {
    let mut index = TwoTableIndex::new();
    let mut dsu = DisjointSets::new(sets.len());
    for (position, &set) in sets.iter().enumerate() {
        let Some(row) = eligible(set) else {
            continue;
        };
        if let Some(first) = index.exact_twin(row.all) {
            if pair_allowed(first, position, group_of) {
                return PairCopyOutcome {
                    matched: true,
                    comparisons: index.comparisons,
                };
            }
            continue;
        }
        let prefix = rarest_prefix(&row, frequencies);
        let mut tested = SmallSet::default();
        let found = index
            .probe_both(row.all, &prefix, |bucket, comparisons| {
                scan_for_any_match(
                    position,
                    row.all,
                    bucket,
                    sets,
                    group_of,
                    &mut tested,
                    comparisons,
                )
            })
            .is_break();
        if found {
            return PairCopyOutcome {
                matched: true,
                comparisons: index.comparisons,
            };
        }
        index.insert(position, row.all, &prefix, &mut dsu);
    }
    PairCopyOutcome {
        matched: false,
        comparisons: index.comparisons,
    }
}

/// Scans one bucket for any allowed match, breaking on the first hit.
fn scan_for_any_match<T: Ord, G: Eq>(
    position: usize,
    set: &[T],
    bucket: &PostingBucket,
    sets: &[&[T]],
    group_of: Option<&dyn Fn(usize) -> G>,
    tested: &mut SmallSet<usize>,
    comparisons: &mut usize,
) -> ControlFlow<()> {
    for &candidate in bucket.members() {
        if !pair_allowed(candidate, position, group_of) || !tested.insert(candidate) {
            continue;
        }
        *comparisons = comparisons.saturating_add(1);
        if sets
            .get(candidate)
            .is_some_and(|other| mostly_shared_sorted(set, other))
        {
            return ControlFlow::Break(());
        }
    }
    ControlFlow::Continue(())
}

/// Mutable state carried across buckets when collecting joined family roots.
struct RootProbeState<'a> {
    /// Union-find connectivity.
    dsu: &'a mut DisjointSets,
    /// Newly joined family roots in discovery order.
    joined: InlineVec<usize, INLINE_U32_CAP>,
    /// Deduplication set for `joined`.
    joined_set: SmallSet<usize>,
    /// Candidates already tested for this arriving member.
    tested: SmallSet<usize>,
}

/// Probes both tables for every distinct existing family root matching `set`.
fn probe_joined_roots<'a, T: Ord + Hash + Copy>(
    index: &mut TwoTableIndex<'a, T>,
    set: &'a [T],
    prefix: &[T],
    sets: &[&[T]],
    dsu: &mut DisjointSets,
) -> InlineVec<usize, INLINE_U32_CAP> {
    let mut state = RootProbeState {
        dsu,
        joined: InlineVec::from_array([0_usize; INLINE_U32_CAP], 0),
        joined_set: SmallSet::default(),
        tested: SmallSet::default(),
    };
    let _done = index.probe_both(set, prefix, |bucket, comparisons| {
        scan_bucket_roots(set, bucket, sets, &mut state, comparisons);
        ControlFlow::Continue(())
    });
    state.joined
}

/// Scans one bucket, skipping uniform roots already joined and restoring
/// `uniform_root` on full scans whose members merged late.
fn scan_bucket_roots<T: Ord>(
    set: &[T],
    bucket: &mut PostingBucket,
    sets: &[&[T]],
    state: &mut RootProbeState<'_>,
    comparisons: &mut usize,
) {
    let uniform = bucket.uniform_root(state.dsu);
    if uniform.is_some_and(|root| state.joined_set.contains(&root)) {
        return;
    }
    let mut broke_early = false;
    for &candidate in bucket.members() {
        let root = state.dsu.find(candidate);
        if state.joined_set.contains(&root) || !state.tested.insert(candidate) {
            continue;
        }
        *comparisons = comparisons.saturating_add(1);
        if sets
            .get(candidate)
            .is_some_and(|other| mostly_shared_sorted(set, other))
        {
            let _new = state.joined_set.insert(root);
            state.joined.push(root);
            if uniform == Some(root) {
                broke_early = true;
                break;
            }
        }
    }
    if !broke_early && uniform.is_none() {
        let _recovered = bucket.recheck_uniform_root(state.dsu);
    }
}

/// Whether `left` and `right` belong to different groups (or no group filter).
fn pair_allowed<G: Eq>(left: usize, right: usize, group_of: Option<&dyn Fn(usize) -> G>) -> bool {
    group_of.is_none_or(|group| group(left) != group(right))
}

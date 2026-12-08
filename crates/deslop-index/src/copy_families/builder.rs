//! Shared two-table (`P` + `F`) rarest-first prefix index and O(1)-merge flat
//! slot-ordered family builder ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT]).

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
const NONE_IDX: usize = usize::MAX;
/// Inline capacity for flat `usize` family indices (`8 * 8 + 8 = 72` bytes).
const INLINE_SLOT_CAP: usize = 8;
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

    /// Probes `prefix -> F` (`|v| >= |p|`) and `all -> P` (`|v| < |p|`).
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

/// Allocates a flat `usize` inline-first buffer filled with `fill` of length `count`.
fn flat_usize(count: usize, fill: usize) -> InlineVec<usize, INLINE_SLOT_CAP> {
    if count <= INLINE_SLOT_CAP {
        InlineVec::from_array([fill; INLINE_SLOT_CAP], count)
    } else {
        flat_usize_heap(count, fill)
    }
}

/// Heap fallback for [`flat_usize`] when `count > INLINE_SLOT_CAP`.
#[cfg(not(kani))]
fn flat_usize_heap(count: usize, fill: usize) -> InlineVec<usize, INLINE_SLOT_CAP> {
    InlineVec::from_vec(vec![fill; count])
}

/// Under Kani, exceeding [`INLINE_SLOT_CAP`] fails verification.
#[cfg(kani)]
fn flat_usize_heap(_count: usize, fill: usize) -> InlineVec<usize, INLINE_SLOT_CAP> {
    InlineVec::overflow_in_kani([fill; INLINE_SLOT_CAP])
}

/// Running singly-linked chain `(head, tail, len)` while splicing slots.
struct Chain {
    /// First member in the chain, or `NONE_IDX` when empty.
    head: usize,
    /// Last member in the chain, or `NONE_IDX` when empty.
    tail: usize,
    /// Number of members in the chain.
    len: usize,
}

impl Chain {
    /// Empty chain sentinel.
    const fn empty() -> Self {
        Self {
            head: NONE_IDX,
            tail: NONE_IDX,
            len: 0,
        }
    }

    /// Appends subchain `(sub_head, sub_tail, sub_len)` onto this chain.
    fn append(&mut self, sub_head: usize, sub_tail: usize, sub_len: usize, nexts: &mut [usize]) {
        if self.head == NONE_IDX {
            self.head = sub_head;
        } else if let Some(link) = nexts.get_mut(self.tail) {
            *link = sub_head;
        }
        self.tail = sub_tail;
        self.len = self.len.saturating_add(sub_len);
    }
}

/// Flat O(1)-merge slot-ordered family store using `usize` indices
/// ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT]).
struct FamilySlots {
    /// Next member in the same family, or [`NONE_IDX`] at the tail.
    next_member: InlineVec<usize, INLINE_SLOT_CAP>,
    /// Head member of each active slot, or [`NONE_IDX`] once consumed by a merge.
    slot_head: InlineVec<usize, INLINE_SLOT_CAP>,
    /// Tail member of each active slot.
    slot_tail: InlineVec<usize, INLINE_SLOT_CAP>,
    /// Member count of each active slot.
    slot_len: InlineVec<usize, INLINE_SLOT_CAP>,
    /// Active slot index currently owned by each union-find root.
    root_slot: InlineVec<usize, INLINE_SLOT_CAP>,
}

impl FamilySlots {
    /// Creates an empty slot store sized for `count` members.
    fn new(count: usize) -> Self {
        Self {
            next_member: flat_usize(count, NONE_IDX),
            slot_head: InlineVec::from_array([NONE_IDX; INLINE_SLOT_CAP], 0),
            slot_tail: InlineVec::from_array([NONE_IDX; INLINE_SLOT_CAP], 0),
            slot_len: InlineVec::from_array([0_usize; INLINE_SLOT_CAP], 0),
            root_slot: flat_usize(count, 0),
        }
    }

    /// Collects `(active_slot, root)` sorted ascending by active slot.
    fn sorted_slots(
        &self,
        joined_roots: &[usize],
    ) -> InlineVec<(usize, usize), INLINE_SLOT_PAIR_CAP> {
        let mut slots = InlineVec::from_array([(0_usize, 0_usize); INLINE_SLOT_PAIR_CAP], 0);
        for &root in joined_roots {
            if let Some(&slot) = self.root_slot.as_slice().get(root) {
                slots.push((slot, root));
            }
        }
        sort_small_or_std(slots.as_mut_slice(), |(l, _), (r, _)| l.cmp(r));
        slots
    }

    /// Detaches `slot`'s chain and appends it onto `chain`.
    fn consume_slot(&mut self, slot: usize, chain: &mut Chain) {
        let Some(&head) = self
            .slot_head
            .as_slice()
            .get(slot)
            .filter(|&&h| h != NONE_IDX)
        else {
            return;
        };
        let Some(&tail) = self.slot_tail.as_slice().get(slot) else {
            return;
        };
        let len = self.slot_len.as_slice().get(slot).copied().unwrap_or(0);
        if let Some(entry) = self.slot_head.as_mut_slice().get_mut(slot) {
            *entry = NONE_IDX;
        }
        chain.append(head, tail, len, self.next_member.as_mut_slice());
    }

    /// Merges `joined_roots` in their current active-slot order, appends
    /// `position`, and places the merged family at the end of the slot list.
    fn merge_into_end(&mut self, position: usize, joined_roots: &[usize], dsu: &mut DisjointSets) {
        let slots = self.sorted_slots(joined_roots);
        let mut chain = Chain::empty();
        for &(slot, root) in slots.as_slice() {
            self.consume_slot(slot, &mut chain);
            let _merged = dsu.union(root, position);
        }
        chain.append(position, position, 1, self.next_member.as_mut_slice());
        let new_slot = self.slot_head.len();
        self.slot_head.push(chain.head);
        self.slot_tail.push(chain.tail);
        self.slot_len.push(chain.len);
        if let Some(slot) = self.root_slot.as_mut_slice().get_mut(dsu.find(position)) {
            *slot = new_slot;
        }
    }

    /// Walks one surviving slot's linked list into a member `Vec`.
    fn collect_chain(&self, head: usize, count: usize) -> Vec<usize> {
        let nexts = self.next_member.as_slice();
        let mut family = Vec::with_capacity(count);
        let mut cursor = Some(head).filter(|&idx| idx != NONE_IDX);
        while let Some(idx) = cursor {
            family.push(idx);
            cursor = nexts.get(idx).copied().filter(|&next| next != NONE_IDX);
        }
        family
    }

    /// Materialises every surviving family of size `>= MIN_FAMILY_ROWS` in slot order.
    fn into_families(self) -> Vec<Vec<usize>> {
        self.slot_head
            .as_slice()
            .iter()
            .zip(self.slot_len.as_slice())
            .filter(|&(&head, &count)| head != NONE_IDX && count >= MIN_FAMILY_ROWS)
            .map(|(&head, &count)| self.collect_chain(head, count))
            .collect()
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
        if probe_any_match(&mut index, position, row.all, &prefix, sets, group_of) {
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

/// Probes both tables for any single allowed edited-copy match for `set`.
fn probe_any_match<'a, T: Ord + Hash + Copy, G: Eq>(
    index: &mut TwoTableIndex<'a, T>,
    position: usize,
    set: &'a [T],
    prefix: &[T],
    sets: &[&[T]],
    group_of: Option<&dyn Fn(usize) -> G>,
) -> bool {
    let mut tested = SmallSet::default();
    index
        .probe_both(set, prefix, |bucket, comparisons| {
            scan_for_any_match(
                position,
                set,
                bucket,
                sets,
                group_of,
                &mut tested,
                comparisons,
            )
        })
        .is_break()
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
    let matched = bucket.members().iter().copied().any(|candidate| {
        if !pair_allowed(candidate, position, group_of) || !tested.insert(candidate) {
            return false;
        }
        *comparisons = comparisons.saturating_add(1);
        sets.get(candidate)
            .is_some_and(|other| mostly_shared_sorted(set, other))
    });
    if matched {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

/// Mutable state carried across buckets when collecting joined family roots.
struct RootProbeState<'a> {
    /// Union-find connectivity.
    dsu: &'a mut DisjointSets,
    /// Newly joined family roots in discovery order.
    joined: InlineVec<usize, INLINE_SLOT_CAP>,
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
) -> InlineVec<usize, INLINE_SLOT_CAP> {
    let mut state = RootProbeState {
        dsu,
        joined: InlineVec::from_array([0_usize; INLINE_SLOT_CAP], 0),
        joined_set: SmallSet::default(),
        tested: SmallSet::default(),
    };
    let _done = index.probe_both(set, prefix, |bucket, comparisons| {
        scan_bucket_roots(set, bucket, sets, &mut state, comparisons);
        ControlFlow::Continue(())
    });
    state.joined
}

/// Tests one bucket candidate against `set`, returning its root if newly joined.
fn probe_bucket_candidate<T: Ord>(
    candidate: usize,
    set: &[T],
    sets: &[&[T]],
    state: &mut RootProbeState<'_>,
    comparisons: &mut usize,
) -> Option<usize> {
    let root = state.dsu.find(candidate);
    if state.joined_set.contains(&root) || !state.tested.insert(candidate) {
        return None;
    }
    *comparisons = comparisons.saturating_add(1);
    let matches = sets
        .get(candidate)
        .is_some_and(|other| mostly_shared_sorted(set, other));
    if matches {
        let _new = state.joined_set.insert(root);
        state.joined.push(root);
        return Some(root);
    }
    None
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
    let broke_early = bucket.members().iter().copied().any(|candidate| {
        probe_bucket_candidate(candidate, set, sets, state, comparisons) == uniform
            && uniform.is_some()
    });
    if !broke_early && uniform.is_none() {
        let _recovered = bucket.recheck_uniform_root(state.dsu);
    }
}

/// Whether `left` and `right` belong to different groups (or no group filter).
fn pair_allowed<G: Eq>(left: usize, right: usize, group_of: Option<&dyn Fn(usize) -> G>) -> bool {
    group_of.is_none_or(|group| group(left) != group(right))
}

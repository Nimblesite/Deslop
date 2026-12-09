//! One stored signature segment: each distinct signature once
//! ([LSH-SIGNATURE-INTERN]).
//!
//! A generated table repeats one row shape thousands of times and every
//! repeat has the same `MinHash` signature. A segment keeps one copy of
//! each distinct signature in `pool` and one `u32` per record in `ids`,
//! so a reader still gets the record's exact signature and the repeats
//! cost four bytes instead of 512.

use std::{collections::HashMap, hash::BuildHasherDefault, ops::Range};

use super::Signature;

/// FNV-1a 64-bit offset basis, the seed of [`digest`].
const DIGEST_SEED: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime, the multiplier of [`digest`].
const DIGEST_PRIME: u64 = 0x0100_0000_01b3;

/// Digest → pool position of the first signature that produced it.
type Lookup = HashMap<u64, u32, BuildHasherDefault<std::collections::hash_map::DefaultHasher>>;

/// A run of signatures, positionally 1:1 with a run of fingerprints,
/// holding each distinct signature once.
#[derive(Debug, Default)]
pub struct SignatureSegment {
    /// Every distinct signature a record refers to, in first-seen order.
    pool: Vec<Signature>,
    /// One pool position per record, in record order.
    ids: Vec<u32>,
    /// Where each pooled signature's digest was first stored.
    lookup: Lookup,
}

impl SignatureSegment {
    /// A segment holding `signatures` in order.
    #[must_use]
    pub fn from_signatures(signatures: Vec<Signature>) -> Self {
        let mut segment = Self::default();
        segment.extend(signatures);
        segment.shrink_to_fit();
        segment
    }

    /// Records in the segment.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether the segment holds no record.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Distinct signatures stored.
    #[must_use]
    pub fn distinct(&self) -> usize {
        self.pool.len()
    }

    /// The signature of the record at `within`.
    #[must_use]
    pub fn get(&self, within: usize) -> Option<&Signature> {
        let id = self.ids.get(within).copied()?;
        self.pool.get(usize::try_from(id).ok()?)
    }

    /// Every record's signature, in record order.
    pub fn iter(&self) -> impl Iterator<Item = &Signature> {
        (0..self.ids.len()).filter_map(|within| self.get(within))
    }

    /// Appends `signatures` after the last record using amortised growth.
    /// Callers merging a shard call [`Self::shrink_to_fit`] once the shard closes,
    /// avoiding O(files * pool) reallocations and lookup rehashes on cold builds.
    pub fn extend(&mut self, signatures: Vec<Signature>) {
        self.ids.reserve(signatures.len());
        for signature in signatures {
            let id = self.intern(&signature);
            self.ids.push(id);
        }
    }

    /// Inserts `signatures` before the record at `within`.
    ///
    /// Counts genuinely new signatures before touching `pool` so an edit
    /// reusing existing shapes allocates nothing, and new shapes take exact
    /// room without doubling `pool` ([LIVE-SCHEDULER-HEAP-STEADY]).
    pub fn splice(&mut self, within: usize, signatures: Vec<Signature>) {
        let held = self.pool.len();
        let unseen = self.count_unseen(&signatures);
        if unseen > 0 {
            self.pool.reserve_exact(unseen);
        }
        let ids: Vec<u32> = signatures
            .into_iter()
            .map(|signature| self.intern(&signature))
            .collect();
        let at = within.min(self.ids.len());
        self.ids.reserve_exact(ids.len());
        drop(self.ids.splice(at..at, ids));
        self.reclaim_after_splice(held);
    }

    /// Counts incoming signatures not already present in `pool`.
    fn count_unseen(&self, signatures: &[Signature]) -> usize {
        signatures
            .iter()
            .filter(|signature| self.find(digest(signature), signature).is_none())
            .count()
    }

    /// Reclaims excess capacity introduced by [`Self::splice`] without
    /// rehashing `lookup` when no distinct signature was added.
    fn reclaim_after_splice(&mut self, held: usize) {
        if self.pool.capacity() > self.pool.len() {
            self.pool.shrink_to_fit();
        }
        if self.pool.len() > held {
            self.lookup.shrink_to_fit();
        }
    }

    /// Removes the records in `range`, then drops every signature no
    /// record refers to, so an edit that replaces a file's records leaves
    /// none of the old signatures behind ([LIVE-SCHEDULER-HEAP-STEADY]).
    pub fn drain(&mut self, range: Range<usize>) {
        let stop = range.end.min(self.ids.len());
        drop(self.ids.drain(range.start.min(stop)..stop));
        self.compact();
        self.ids.shrink_to_fit();
    }

    /// Existing pool position for `signature` under `key`, if already stored.
    fn find(&self, key: u64, signature: &Signature) -> Option<u32> {
        self.lookup.get(&key).copied().filter(|&id| {
            usize::try_from(id)
                .ok()
                .and_then(|slot| self.pool.get(slot))
                .is_some_and(|stored| stored == signature)
        })
    }

    /// The pool position of `signature`, storing it when it is new.
    fn intern(&mut self, signature: &Signature) -> u32 {
        let key = digest(signature);
        self.find(key, signature)
            .unwrap_or_else(|| self.store(key, signature))
    }

    /// Stores a signature the pool does not hold and returns its position.
    /// A digest another signature already claimed keeps its first owner:
    /// the newcomer is stored unshared, which costs space and nothing else.
    fn store(&mut self, key: u64, signature: &Signature) -> u32 {
        let id = u32::try_from(self.pool.len()).unwrap_or(u32::MAX);
        self.pool.push(*signature);
        let _first = self.lookup.entry(key).or_insert(id);
        id
    }

    /// Drops every pooled signature no record refers to, in place: the
    /// survivors keep their order and no second copy of them is made.
    fn compact(&mut self) {
        let remap = self.live_positions();
        if remap.iter().all(Option::is_some) {
            return;
        }
        self.retain_live_pool(&remap);
        self.remap_ids(&remap);
        self.pool.shrink_to_fit();
        self.reindex();
    }

    /// Keeps only pool entries marked live in `remap`, preserving order.
    fn retain_live_pool(&mut self, remap: &[Option<u32>]) {
        let mut slot = 0_usize;
        self.pool.retain(|_| {
            let live = remap.get(slot).is_some_and(Option::is_some);
            slot = slot.saturating_add(1);
            live
        });
    }

    /// Updates record pool indices through `remap` after dead slots drop.
    fn remap_ids(&mut self, remap: &[Option<u32>]) {
        for id in &mut self.ids {
            let moved = usize::try_from(*id)
                .ok()
                .and_then(|old| remap.get(old).copied());
            *id = moved.flatten().unwrap_or(*id);
        }
    }

    /// For each pool position, its position once dead ones are dropped;
    /// `None` when no record refers to it.
    fn live_positions(&self) -> Vec<Option<u32>> {
        let mut live = vec![false; self.pool.len()];
        for &id in &self.ids {
            if let Some(flag) = usize::try_from(id).ok().and_then(|slot| live.get_mut(slot)) {
                *flag = true;
            }
        }
        let mut next = 0_u32;
        live.into_iter()
            .map(|used| {
                used.then(|| {
                    let position = next;
                    next = next.saturating_add(1);
                    position
                })
            })
            .collect()
    }

    /// Rebuilds the digest lookup over the current pool.
    fn reindex(&mut self) {
        self.lookup.clear();
        for (slot, signature) in self.pool.iter().enumerate() {
            let id = u32::try_from(slot).unwrap_or(u32::MAX);
            let _first = self.lookup.entry(digest(signature)).or_insert(id);
        }
        self.lookup.shrink_to_fit();
    }

    /// Returns unused capacity once a segment has taken its last record.
    pub fn shrink_to_fit(&mut self) {
        self.pool.shrink_to_fit();
        self.ids.shrink_to_fit();
        self.lookup.shrink_to_fit();
    }

    #[cfg(test)]
    /// Current backing capacity of `pool`, for amortised-growth tests.
    pub(super) fn pool_capacity(&self) -> usize {
        self.pool.capacity()
    }

    #[cfg(test)]
    /// Backing pointer of `pool`, for zero-reallocation tests.
    pub(super) fn pool_ptr(&self) -> *const Signature {
        self.pool.as_ptr()
    }
}

impl From<Vec<Signature>> for SignatureSegment {
    fn from(signatures: Vec<Signature>) -> Self {
        Self::from_signatures(signatures)
    }
}

impl<'a> IntoIterator for &'a SignatureSegment {
    type Item = &'a Signature;
    type IntoIter = Box<dyn Iterator<Item = &'a Signature> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

/// FNV-1a fold of a signature's slots.
fn digest(signature: &Signature) -> u64 {
    signature.iter().fold(DIGEST_SEED, |state, &slot| {
        (state ^ u64::from(slot)).wrapping_mul(DIGEST_PRIME)
    })
}

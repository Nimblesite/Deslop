//! Deterministic FNV-1a 64-bit hashing, small-table-first map/set containers
//! backed by [`crate::inline_vec::InlineVec`], and small-slice stable sort used
//! by `deslop-index`.

use std::{cmp::Ordering, hash::Hash};
#[cfg(not(kani))]
use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
};

use crate::inline_vec::InlineVec;

/// Maximum slice length sorted with stable in-place insertion sort before
/// delegating to `slice::sort_by`.
const SMALL_SORT_MAX: usize = 16;
/// Maximum entries kept inline before spilling to a hash map.
const SMALL_MAP_MAX: usize = 8;
/// FNV-1a 64-bit offset basis.
#[cfg(not(kani))]
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime multiplier.
#[cfg(not(kani))]
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// Deterministic 64-bit FNV-1a hasher for in-memory per-cluster indices.
#[cfg(not(kani))]
#[derive(Debug, Default)]
pub(crate) struct FnvHasher(u64);

#[cfg(not(kani))]
impl FnvHasher {
    /// Returns the running FNV state, seeding from the offset basis on first use.
    const fn state(&self) -> u64 {
        if self.0 == 0 {
            FNV_OFFSET_BASIS
        } else {
            self.0
        }
    }

    /// Mixes one integer word into the FNV state without byte-loop overhead.
    fn mix_u64(&mut self, word: u64) {
        self.0 = (self.state() ^ word).wrapping_mul(FNV_PRIME);
    }
}

#[cfg(not(kani))]
impl Hasher for FnvHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut state = self.state();
        for &byte in bytes {
            state ^= u64::from(byte);
            state = state.wrapping_mul(FNV_PRIME);
        }
        self.0 = state;
    }

    fn write_u8(&mut self, value: u8) {
        self.mix_u64(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.mix_u64(value);
    }

    fn write_usize(&mut self, value: usize) {
        self.mix_u64(u64::try_from(value).unwrap_or(u64::MAX));
    }
}

/// Deterministic FNV-keyed `HashMap`.
#[cfg(not(kani))]
pub(crate) type FnvMap<K, V> = HashMap<K, V, BuildHasherDefault<FnvHasher>>;

/// Stack-inline-first map backed by [`InlineVec`] that spills to `FnvMap` past
/// [`SMALL_MAP_MAX`].
#[derive(Debug)]
pub(crate) enum SmallMap<K, V> {
    /// Stack-inline storage for small populations (`<= SMALL_MAP_MAX` entries).
    Small(InlineVec<Option<(K, V)>, SMALL_MAP_MAX>),
    /// `O(1)` hash storage for corpus-scale tables.
    #[cfg(not(kani))]
    Large(FnvMap<K, V>),
}

impl<K, V> Default for SmallMap<K, V> {
    fn default() -> Self {
        Self::Small(InlineVec::new_none())
    }
}

impl<K: Eq + Hash, V> SmallMap<K, V> {
    /// True when the map holds zero entries.
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Small(entries) => entries.is_empty(),
            #[cfg(not(kani))]
            Self::Large(map) => map.is_empty(),
        }
    }

    /// Looks up `key` by reference.
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        match self {
            Self::Small(entries) => {
                for (stored, value) in entries.as_slice().iter().flatten() {
                    if stored == key {
                        return Some(value);
                    }
                }
                None
            }
            #[cfg(not(kani))]
            Self::Large(map) => map.get(key),
        }
    }

    /// Looks up `key` mutably.
    pub(crate) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        match self {
            Self::Small(entries) => {
                for (stored, value) in entries.as_mut_slice().iter_mut().flatten() {
                    if stored == key {
                        return Some(value);
                    }
                }
                None
            }
            #[cfg(not(kani))]
            Self::Large(map) => map.get_mut(key),
        }
    }

    /// Inserts `(key, value)` if absent, or replaces the existing value.
    pub(crate) fn insert(&mut self, key: K, value: V) {
        match self {
            Self::Small(entries) => {
                for (stored, existing) in entries.as_mut_slice().iter_mut().flatten() {
                    if *stored == key {
                        *existing = value;
                        return;
                    }
                }
                if entries.len() < SMALL_MAP_MAX {
                    entries.push(Some((key, value)));
                    return;
                }
                self.spill_and_insert(key, value);
            }
            #[cfg(not(kani))]
            Self::Large(map) => {
                let _previous = map.insert(key, value);
            }
        }
    }

    /// Updates `key`'s entry in place, inserting `V::default()` first if absent,
    /// scanning the inline table at most once.
    pub(crate) fn update_or_default(&mut self, key: K, update: impl FnOnce(&mut V))
    where
        V: Default,
    {
        match self {
            Self::Small(entries) => {
                for (stored, value) in entries.as_mut_slice().iter_mut().flatten() {
                    if *stored == key {
                        update(value);
                        return;
                    }
                }
                let mut value = V::default();
                update(&mut value);
                if entries.len() < SMALL_MAP_MAX {
                    entries.push(Some((key, value)));
                    return;
                }
                self.spill_and_insert(key, value);
            }
            #[cfg(not(kani))]
            Self::Large(map) => {
                update(map.entry(key).or_default());
            }
        }
    }

    /// Moves all inline entries into an [`FnvMap`] and inserts `(key, value)`.
    #[cfg(not(kani))]
    fn spill_and_insert(&mut self, key: K, value: V) {
        let mut map = FnvMap::default();
        if let Self::Small(entries) = std::mem::take(self) {
            for (stored_key, stored_val) in entries.into_some_iter() {
                let _prev = map.insert(stored_key, stored_val);
            }
        }
        let _prev = map.insert(key, value);
        *self = Self::Large(map);
    }

    /// Delegates overflow under Kani to [`InlineVec::push`]'s single Kani check.
    #[cfg(kani)]
    fn spill_and_insert(&mut self, key: K, value: V) {
        if let Self::Small(entries) = self {
            entries.push(Some((key, value)));
        }
    }
}

/// Stably sorts `slice` by `cmp`, using a tight in-place insertion sort for
/// small slices (`<= SMALL_SORT_MAX`) and `slice::sort_by` for larger ones.
pub(crate) fn sort_small_or_std<T, F>(slice: &mut [T], mut cmp: F)
where
    F: FnMut(&T, &T) -> Ordering,
{
    if slice.len() <= SMALL_SORT_MAX {
        insertion_sort_by(slice, &mut cmp);
    } else {
        sort_large_slice(slice, cmp);
    }
}

/// Delegates large slices (`> SMALL_SORT_MAX`) to `slice::sort_by`.
#[cfg(not(kani))]
fn sort_large_slice<T, F: FnMut(&T, &T) -> Ordering>(slice: &mut [T], cmp: F) {
    slice.sort_by(cmp);
}

/// Under Kani, exceeding [`SMALL_SORT_MAX`] fails verification rather than
/// symbolically expanding stdlib `driftsort`.
#[cfg(kani)]
fn sort_large_slice<T, F: FnMut(&T, &T) -> Ordering>(_slice: &mut [T], _cmp: F) {
    kani::assert(false, "Kani harness exceeded SMALL_SORT_MAX");
}

/// Stable in-place insertion sort with zero slice indexing.
fn insertion_sort_by<T, F: FnMut(&T, &T) -> Ordering>(slice: &mut [T], cmp: &mut F) {
    for idx in 1..slice.len() {
        let mut cursor = idx;
        while cursor > 0 {
            let prev = cursor.saturating_sub(1);
            let should_swap = match (slice.get(prev), slice.get(cursor)) {
                (Some(left), Some(right)) => cmp(left, right) == Ordering::Greater,
                _ => false,
            };
            if !should_swap {
                break;
            }
            slice.swap(prev, cursor);
            cursor = prev;
        }
    }
}

/// Stack-inline-first set backed by [`SmallMap`].
#[derive(Debug)]
pub(crate) struct SmallSet<K>(SmallMap<K, bool>);

impl<K> Default for SmallSet<K> {
    fn default() -> Self {
        Self(SmallMap::default())
    }
}

impl<K: Eq + Hash> SmallSet<K> {
    /// True when `key` is already stored.
    pub(crate) fn contains(&self, key: &K) -> bool {
        self.0.get(key).is_some()
    }

    /// Inserts `key`, returning `true` when it was newly added, scanning once.
    pub(crate) fn insert(&mut self, key: K) -> bool {
        let mut inserted = false;
        self.0.update_or_default(key, |present| {
            if !*present {
                *present = true;
                inserted = true;
            }
        });
        inserted
    }
}

#[cfg(test)]
mod tests {
    use super::{sort_small_or_std, SmallMap, SmallSet};

    #[test]
    fn small_map_spills_past_inline_capacity_without_losing_entries() {
        let mut map: SmallMap<usize, usize> = SmallMap::default();
        assert!(map.is_empty());
        for key in 0..40 {
            map.insert(key, key * 10);
            if key == 10 {
                assert_eq!(map.get(&10), Some(&100));
                map.update_or_default(10, |slot| *slot += 5);
                assert_eq!(map.get(&10), Some(&105));
            }
        }
        assert!(!map.is_empty());
        for key in 0..40 {
            let expected = if key == 10 { 105 } else { key * 10 };
            assert_eq!(map.get(&key), Some(&expected));
        }
        if let Some(slot) = map.get_mut(&25) {
            *slot = 999;
        }
        assert_eq!(map.get(&25), Some(&999));
        map.update_or_default(5, |slot| *slot += 1);
        assert_eq!(map.get(&5), Some(&51));
    }

    #[test]
    fn small_set_and_sort_preserve_stability_on_small_and_large_inputs() {
        let mut set: SmallSet<usize> = SmallSet::default();
        for key in 0..32 {
            assert!(set.insert(key));
            assert!(!set.insert(key));
            assert!(set.contains(&key));
        }
        let mut small = vec![(3, 0), (1, 1), (2, 2), (1, 3)];
        sort_small_or_std(&mut small, |(l, _), (r, _)| l.cmp(r));
        assert_eq!(small, vec![(1, 1), (1, 3), (2, 2), (3, 0)]);

        let mut large: Vec<(usize, usize)> = (0..32).map(|idx| (idx % 4, idx)).collect();
        sort_small_or_std(&mut large, |(l, _), (r, _)| l.cmp(r));
        for bucket in 0..4 {
            let indices: Vec<usize> = large
                .iter()
                .filter(|&&(key, _)| key == bucket)
                .map(|&(_, idx)| idx)
                .collect();
            let expected: Vec<usize> = (bucket..32).step_by(4).collect();
            assert_eq!(indices, expected);
        }
    }
}

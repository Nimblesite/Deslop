//! Contiguous compressed-sparse-row posting table for [`super::CompactRecoveryIndex`]
//! ([PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY], [LIVE-SCHEDULER-HEAP-STEADY]).

/// Contiguous compressed-sparse-row posting table: sorted unique key digests
/// with prefix-sum slice boundaries into one flat `u32` postings array.
#[derive(Debug, Default)]
pub(super) struct FlatTable {
    /// Sorted unique 64-bit key digests (`len == K`).
    keys: Box<[u64]>,
    /// Start offsets into `postings` (`len == K + 1`, last == `postings.len()`).
    offsets: Box<[u32]>,
    /// Concatenated sorted, deduplicated `u32` corpus fingerprint indices.
    postings: Box<[u32]>,
}

impl FlatTable {
    /// Builds a tightly-sized [`FlatTable`] from unsorted `(digest, fp_idx)` pairs.
    pub(super) fn from_pairs(mut pairs: Vec<(u64, u32)>) -> Option<Self> {
        if pairs.is_empty() {
            return Some(Self::default());
        }
        pairs.sort_unstable();
        pairs.dedup();
        let total = u32::try_from(pairs.len()).ok()?;
        let distinct = count_distinct_keys(&pairs);
        let mut keys = Vec::with_capacity(distinct);
        let mut offsets = Vec::with_capacity(distinct.saturating_add(1));
        let mut postings = Vec::with_capacity(pairs.len());
        for (digest, fp) in pairs {
            if keys.last().copied() != Some(digest) {
                keys.push(digest);
                offsets.push(u32::try_from(postings.len()).ok()?);
            }
            postings.push(fp);
        }
        offsets.push(total);
        Some(Self {
            keys: keys.into_boxed_slice(),
            offsets: offsets.into_boxed_slice(),
            postings: postings.into_boxed_slice(),
        })
    }

    /// Returns the sorted posting slice for `digest`, or empty when absent.
    pub(super) fn get(&self, digest: u64) -> &[u32] {
        let Ok(idx) = self.keys.binary_search(&digest) else {
            return &[];
        };
        self.slice_at(idx)
    }

    /// Returns the sorted posting slice at key slot `idx`.
    fn slice_at(&self, idx: usize) -> &[u32] {
        let Some((&start, &end)) = self
            .offsets
            .get(idx)
            .zip(self.offsets.get(idx.saturating_add(1)))
        else {
            return &[];
        };
        let (start, end) = (
            usize::try_from(start).unwrap_or(0),
            usize::try_from(end).unwrap_or(0),
        );
        self.postings.get(start..end).unwrap_or(&[])
    }

    /// Re-indexes every stored posting by `remap`, dropping removed entries
    /// and empty keys so deleted files return all pages immediately.
    pub(super) fn remapped(self, remap: &dyn Fn(usize) -> Option<usize>) -> Option<Self> {
        let mut keys = Vec::with_capacity(self.keys.len());
        let mut offsets = Vec::with_capacity(self.offsets.len());
        let mut postings = Vec::with_capacity(self.postings.len());
        let mut bucket_buf = Vec::new();
        for (idx, &digest) in self.keys.iter().enumerate() {
            let Some((&start, &end)) = self
                .offsets
                .get(idx)
                .zip(self.offsets.get(idx.saturating_add(1)))
            else {
                continue;
            };
            let (s, e) = (
                usize::try_from(start).unwrap_or(0),
                usize::try_from(end).unwrap_or(0),
            );
            bucket_buf.clear();
            for &old_u32 in self.postings.get(s..e).unwrap_or(&[]) {
                let old = usize::try_from(old_u32).ok()?;
                if let Some(new_idx) = remap(old) {
                    bucket_buf.push(u32::try_from(new_idx).ok()?);
                }
            }
            if !bucket_buf.is_empty() {
                bucket_buf.sort_unstable();
                bucket_buf.dedup();
                keys.push(digest);
                offsets.push(u32::try_from(postings.len()).ok()?);
                postings.extend_from_slice(&bucket_buf);
            }
        }
        if keys.is_empty() {
            return Some(Self::default());
        }
        offsets.push(u32::try_from(postings.len()).ok()?);
        Some(Self {
            keys: keys.into_boxed_slice(),
            offsets: offsets.into_boxed_slice(),
            postings: postings.into_boxed_slice(),
        })
    }

    /// Merges a batch of new `(digest, fp_idx)` pairs into `self` in one
    /// `O(N + M)` sorted linear merge without re-sorting existing postings.
    pub(super) fn merge_batch(&mut self, mut added: Vec<(u64, u32)>) {
        if added.is_empty() {
            return;
        }
        added.sort_unstable();
        added.dedup();
        if let Some(rebuilt) = merge_sorted_into_table(self, &added) {
            *self = rebuilt;
        }
    }

    /// Heap bytes occupied by this table's three contiguous arrays.
    pub(super) fn heap_bytes(&self) -> usize {
        self.keys
            .len()
            .saturating_mul(std::mem::size_of::<u64>())
            .saturating_add(
                self.offsets
                    .len()
                    .saturating_mul(std::mem::size_of::<u32>()),
            )
            .saturating_add(
                self.postings
                    .len()
                    .saturating_mul(std::mem::size_of::<u32>()),
            )
    }
}

/// Linearly merges sorted, deduplicated `added` `(digest, fp)` pairs into
/// `existing` in `O(|existing| + |added|)` time with zero re-sorting.
fn merge_sorted_into_table(existing: &FlatTable, added: &[(u64, u32)]) -> Option<FlatTable> {
    let mut keys = Vec::with_capacity(existing.keys.len().saturating_add(added.len()));
    let mut offsets = Vec::with_capacity(keys.capacity().saturating_add(1));
    let mut postings = Vec::with_capacity(existing.postings.len().saturating_add(added.len()));
    let (mut old_k, mut add_i) = (0_usize, 0_usize);
    while old_k < existing.keys.len() || add_i < added.len() {
        let old_key = existing.keys.get(old_k).copied();
        let add_key = added.get(add_i).map(|&(k, _)| k);
        let next_key = match (old_key, add_key) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        keys.push(next_key);
        offsets.push(u32::try_from(postings.len()).ok()?);
        let old_slice = if old_key == Some(next_key) {
            let slice = existing.slice_at(old_k);
            old_k = old_k.saturating_add(1);
            slice
        } else {
            &[]
        };
        let add_start = add_i;
        while added.get(add_i).is_some_and(|&(k, _)| k == next_key) {
            add_i = add_i.saturating_add(1);
        }
        let add_slice = added.get(add_start..add_i).unwrap_or(&[]);
        merge_sorted_u32_bucket(old_slice, add_slice, &mut postings);
    }
    if keys.is_empty() {
        return Some(FlatTable::default());
    }
    offsets.push(u32::try_from(postings.len()).ok()?);
    Some(FlatTable {
        keys: keys.into_boxed_slice(),
        offsets: offsets.into_boxed_slice(),
        postings: postings.into_boxed_slice(),
    })
}

/// Merges sorted `old_slice` and sorted `add_slice` (keyed by second field) into
/// `out` without duplicates.
fn merge_sorted_u32_bucket(old_slice: &[u32], add_slice: &[(u64, u32)], out: &mut Vec<u32>) {
    let (mut i, mut j) = (0_usize, 0_usize);
    while let (Some(&a), Some(&(_, b))) = (old_slice.get(i), add_slice.get(j)) {
        match a.cmp(&b) {
            std::cmp::Ordering::Less => {
                out.push(a);
                i = i.saturating_add(1);
            }
            std::cmp::Ordering::Greater => {
                out.push(b);
                j = j.saturating_add(1);
            }
            std::cmp::Ordering::Equal => {
                out.push(a);
                i = i.saturating_add(1);
                j = j.saturating_add(1);
            }
        }
    }
    if let Some(rest) = old_slice.get(i..) {
        out.extend_from_slice(rest);
    }
    if let Some(rest) = add_slice.get(j..) {
        out.extend(rest.iter().map(|&(_, fp)| fp));
    }
}

/// Counts distinct leading keys in a sorted `(u64, u32)` slice.
fn count_distinct_keys(sorted: &[(u64, u32)]) -> usize {
    let mut distinct = 0_usize;
    let mut prev: Option<u64> = None;
    for &(key, _) in sorted {
        if prev != Some(key) {
            distinct = distinct.saturating_add(1);
            prev = Some(key);
        }
    }
    distinct
}

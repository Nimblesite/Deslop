//! Bounded per-range memoisation for [`ParseCache`]
//! ([PERF-FLUTTER-TODO-CORPUS], [PERF-FLUTTER-TODO-MEMORY]): the capped
//! get-or-compute cells behind the filter queries a corpus-scale report
//! asks repeatedly per member range. Split from the parent module,
//! which owns the cache type and the CST/LRU machinery.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use super::{
    super::{body_shape::OwnedShapeToken, calls::CallShape, polymorphic::OwnedSubject},
    locked, CallSequence, ParseCache, Snippet, SnippetKey,
};

/// Most cells each cache may retain. Beyond the cap a value is
/// recomputed on demand — results are identical, only reuse ends, so
/// the resident cost of memoisation stays bounded on corpus-scale runs
/// ([PERF-FLUTTER-TODO-MEMORY]).
const CALL_SHAPE_MEMO_MAX: usize = 131_072;
/// Cap for the call-sequence cells.
const CALL_SEQUENCE_MEMO_MAX: usize = 65_536;
/// Cap for the signature-only body streams.
const SIGNATURE_SHAPE_MEMO_MAX: usize = 65_536;
/// Cap for the polymorphic subject cells. Cells are small (a digest,
/// a name, bases), so the cap is set against the corpus member
/// population rather than a fraction of it.
const SUBJECT_MEMO_MAX: usize = 524_288;
/// Cap for the function body-digest cells.
const BODY_DIGEST_MEMO_MAX: usize = 262_144;

/// Cap for the data-row cover verdicts: one flag per member range.
const DATA_ROW_COVER_MEMO_MAX: usize = 524_288;
/// Cap for memoised shape-family noise convictions.
const SHAPE_FAMILY_VERDICT_MEMO_MAX: usize = 65_536;

/// Key for memoised shape-family noise convictions: `(family_index, sorted_hashes)`.
pub(super) type ShapeFamilyKey = (usize, Vec<[u8; 32]>);

/// Get-or-compute for a memo of plain values. Computed outside the lock, like
/// every other cell: the walk behind a value can cover a whole function body,
/// and holding the memo across it would serialise every worker in the sharded
/// noise split.
fn memo_value<T: Copy>(
    map: &Mutex<HashMap<SnippetKey, T>>,
    key: SnippetKey,
    cap: usize,
    compute: impl FnOnce() -> T,
) -> T {
    if let Some(hit) = locked(map).get(&key) {
        return *hit;
    }
    let computed = compute();
    let mut map = locked(map);
    if map.len() < cap {
        let _previous = map.insert(key, computed);
    }
    computed
}

/// Shared get-or-compute for one memo map: returns the memoised value,
/// computing and (within the cap) storing it on a miss. `None` results
/// are stored too — "no enclosing call" is as expensive to rederive as
/// the value itself.
fn memo_entry<T>(
    map: &Mutex<HashMap<SnippetKey, Option<Arc<T>>>>,
    key: SnippetKey,
    cap: usize,
    compute: impl FnOnce() -> Option<T>,
) -> Option<Arc<T>> {
    memo_shared(map, key, cap, || compute().map(Arc::new))
}

/// The memo key of `snippet`'s range.
fn range_key(snippet: &Snippet<'_>) -> SnippetKey {
    (snippet.file_id, snippet.range.start, snippet.range.end)
}

/// [`memo_entry`] for a value already shared: the cell holds the same
/// allocation the compute returned, so cells of many keys can point at one.
fn memo_shared<T: ?Sized>(
    map: &Mutex<HashMap<SnippetKey, Option<Arc<T>>>>,
    key: SnippetKey,
    cap: usize,
    compute: impl FnOnce() -> Option<Arc<T>>,
) -> Option<Arc<T>> {
    if let Some(hit) = locked(map).get(&key) {
        return hit.clone();
    }
    let computed = compute();
    let mut map = locked(map);
    if map.len() < cap {
        let _replaced = map.insert(key, computed.clone());
    }
    computed
}

impl ParseCache {
    /// Returns an already-resident CST for `file_id` without parsing or evicting.
    #[cfg(test)]
    pub(in super::super) fn cached_tree(
        &self,
        file_id: crate::state::FileId,
    ) -> Option<Arc<tree_sitter::Tree>> {
        let lookup = locked(&self.trees).hit(file_id);
        match lookup {
            super::tree_store::Lookup::Remembered(cached) => cached,
            super::tree_store::Lookup::Absent => None,
        }
    }

    /// The enclosing-call [`CallShape`] for `snippet`'s range,
    /// memoised ([PERF-FLUTTER-TODO-CORPUS]).
    pub(crate) fn call_shape(
        &self,
        snippet: &Snippet<'_>,
        compute: impl FnOnce() -> Option<Arc<CallShape>>,
    ) -> Option<Arc<CallShape>> {
        memo_shared(
            &self.call_shapes,
            range_key(snippet),
            CALL_SHAPE_MEMO_MAX,
            compute,
        )
    }

    /// [CLONE-NOISE-LITERAL-VARIATION-CALLS-BOUNDED-MEMO] The
    /// [`CallShape`] of the call node spanning `key`, shared by every
    /// member that call encloses. Members inside one immediately-invoked
    /// wrapper all resolve to the wrapper's call, whose shape spans the
    /// module; one cell per call keeps that cost once per module, not
    /// once per member.
    pub(crate) fn call_node_shape(
        &self,
        key: SnippetKey,
        compute: impl FnOnce() -> Option<CallShape>,
    ) -> Option<Arc<CallShape>> {
        memo_entry(&self.call_node_shapes, key, CALL_SHAPE_MEMO_MAX, compute)
    }

    /// The fused call-sequence cell for `snippet`'s range, memoised
    /// ([PERF-FLUTTER-TODO-CORPUS]).
    pub(crate) fn call_sequence(
        &self,
        snippet: &Snippet<'_>,
        compute: impl FnOnce() -> Option<CallSequence>,
    ) -> Option<Arc<CallSequence>> {
        memo_entry(
            &self.call_sequences,
            range_key(snippet),
            CALL_SEQUENCE_MEMO_MAX,
            compute,
        )
    }

    /// The signature-only body stream for `snippet`'s range, memoised
    /// ([PERF-FLUTTER-TODO-CORPUS]).
    pub(crate) fn signature_shape(
        &self,
        snippet: &Snippet<'_>,
        compute: impl FnOnce() -> Option<Vec<OwnedShapeToken>>,
    ) -> Option<Arc<[OwnedShapeToken]>> {
        memo_shared(
            &self.signature_shapes,
            range_key(snippet),
            SIGNATURE_SHAPE_MEMO_MAX,
            || compute().map(Arc::from),
        )
    }

    /// The polymorphic subject for `snippet`'s range, memoised
    /// ([PERF-FLUTTER-TODO-CORPUS]).
    pub(crate) fn subject(
        &self,
        snippet: &Snippet<'_>,
        compute: impl FnOnce() -> Option<OwnedSubject>,
    ) -> Option<Arc<OwnedSubject>> {
        memo_entry(
            &self.subjects,
            range_key(snippet),
            SUBJECT_MEMO_MAX,
            compute,
        )
    }

    /// The body-shape digest for the function covering `(file, start,
    /// end)`, memoised by the function's own range so sibling members
    /// of one function share the walk.
    pub(crate) fn body_digest_opt(
        &self,
        key: SnippetKey,
        compute: impl FnOnce() -> Option<[u8; 32]>,
    ) -> Option<[u8; 32]> {
        if let Some(hit) = locked(&self.body_digests).get(&key) {
            return Some(*hit);
        }
        let computed = compute()?;
        let mut map = locked(&self.body_digests);
        if map.len() < BODY_DIGEST_MEMO_MAX {
            let _previous = map.insert(key, computed);
        }
        drop(map);
        Some(computed)
    }

    /// Memoised shape-family noise conviction for `(family_index, shapes)`.
    pub(crate) fn shape_family_verdict(
        &self,
        key: ShapeFamilyKey,
        compute: impl FnOnce() -> Option<super::super::NoiseFilter>,
    ) -> Option<super::super::NoiseFilter> {
        if let Some(hit) = locked(&self.shape_family_verdicts).get(&key) {
            return *hit;
        }
        let computed = compute();
        let mut map = locked(&self.shape_family_verdicts);
        if map.len() < SHAPE_FAMILY_VERDICT_MEMO_MAX {
            let _previous = map.insert(key, computed);
        }
        drop(map);
        computed
    }

    /// [DECISION-MEMBER-WALK] Whether `snippet`'s range covers whole
    /// data rows, memoised: a table's members are asked once per containing
    /// cluster and once per stage, and each ask walks the table's rows.
    pub(crate) fn data_row_cover(
        &self,
        snippet: &Snippet<'_>,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        memo_value(
            &self.data_row_covers,
            range_key(snippet),
            DATA_ROW_COVER_MEMO_MAX,
            compute,
        )
    }

    /// Memoised entry count for `call_shapes` (work-counter perf gates, #700).
    #[cfg(test)]
    pub(crate) fn call_shape_entries(&self) -> usize {
        locked(&self.call_shapes).len()
    }

    /// Memoised entry count for `call_sequences` (work-counter perf gates, #700).
    #[cfg(test)]
    pub(crate) fn call_sequence_entries(&self) -> usize {
        locked(&self.call_sequences).len()
    }

    /// Memoised entry count for `subjects` (work-counter perf gates, #700).
    #[cfg(test)]
    pub(crate) fn subject_entries(&self) -> usize {
        locked(&self.subjects).len()
    }

    /// Memoised entry count for `body_digests` (work-counter perf gates, #700).
    #[cfg(test)]
    pub(crate) fn body_digest_entries(&self) -> usize {
        locked(&self.body_digests).len()
    }

    /// Recorded call count for one noise filter (work-counter perf gates, #700).
    #[cfg(test)]
    pub(crate) fn noise_filter_calls(&self, filter: super::super::NoiseFilter) -> u64 {
        locked(&self.noise)
            .get(filter.label())
            .map_or(0, |counters| counters.calls)
    }

    /// Number of languages whose corpus-wide contract index was built (#700/#616).
    #[cfg(test)]
    pub(crate) fn contract_index_count(&self) -> usize {
        locked(&self.contracts).len()
    }
}

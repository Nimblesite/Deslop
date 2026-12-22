//! Canonical flat corpus storage for [`super::PipelineSession`]
//! ([PIPELINE-INCREMENTAL-ANALYSIS-REUSE]).
//!
//! The single owned copy of every fingerprint, `MinHash` signature, and
//! normalised tree, held flat in ascending workspace-relative-path
//! order ([PIPELINE-DETERMINISM]) with one span per live file. A live
//! change splices exactly one file's records in place; a render pass
//! borrows the flat slices as they are. The audited alternative —
//! re-flattening an owned copy of the whole corpus on every render —
//! duplicated ~157 MiB of signature bytes alone on the pinned tokio
//! benchmark corpus, a +241 MB warm-RSS regression.
//!
//! The path order is not cosmetic: a render borrows these slices as
//! they are, so a splice that appends a changed file's records instead
//! of inserting them at the file's sort position renders its occurrence
//! — and the `summary` line built from it — in edit-arrival order.
//! Pinned by `deslop/tests/live_session_equivalence.rs`.

use std::path::{Path, PathBuf};

use super::{
    anchors::ComparisonAnchors,
    pair_ledger::{FileSpan, StoreChanges},
};
use crate::{
    fingerprint::Fingerprint,
    lsh::{Signature, SignatureSegment, SlotCodes},
    state::FileId,
};

/// Shrinks `vec` to its live length whenever it retains unused capacity
/// ([LIVE-SCHEDULER-HEAP-STEADY]).
fn reclaim_vec_slack<T>(vec: &mut Vec<T>) {
    if vec.capacity() > vec.len() {
        vec.shrink_to_fit();
    }
}

/// One live file's span of the flat storage: its identity, its sort
/// key, and how many fingerprint (and, positionally 1:1, signature)
/// records it owns.
#[derive(Debug)]
pub(super) struct StoreEntry {
    /// Session-scoped id of the file this entry describes.
    pub(super) file_id: FileId,
    /// Workspace-relative sort key. A property of workspace *state*,
    /// never of edit history ([PIPELINE-DETERMINISM]): [`FileId`]s are
    /// append-only, so id order would re-shuffle identical source after
    /// a delete + re-add and move rendered ranges and metrics. The id
    /// is only a tie-breaker so a pathological duplicate registration
    /// cannot make the order ambiguous.
    pub(super) path_key: PathBuf,
    /// Number of fingerprints this file contributes to the flat slices.
    pub(super) fingerprint_count: usize,
}

impl StoreEntry {
    /// This entry's `(path key, id)` sort key.
    fn sort_key(&self) -> (&Path, FileId) {
        (&self.path_key, self.file_id)
    }
}

/// Flat, path-ordered corpus storage with per-file spans.
///
/// Entry presence here is the single source of truth for "which files
/// currently contribute fingerprints to the corpus."
#[derive(Debug, Default)]
pub(super) struct CorpusStore {
    /// Per-file spans in ascending [`StoreEntry::sort_key`] order.
    entries: Vec<StoreEntry>,
    /// Every live fingerprint, flattened in entry order.
    fingerprints: Vec<Fingerprint>,
    /// One `MinHash` signature per fingerprint, positionally 1:1
    /// ([PIPELINE-INCREMENTAL-ANALYSIS-REUSE]), stored as contiguous
    /// segments — one per corpus-build shard, in shard (sorted-path)
    /// order — so a parallel build never merges the multi-GB
    /// population into one vector
    /// ([PERF-FLUTTER-TODO-MEMORY]).
    signatures: Vec<SignatureSegment>,
    /// The dictionary every segment is coded by ([LSH-SIGNATURE-SLOT-CODES]).
    slot_codes: SlotCodes,
    /// Discovery's exact-copy anchors over these fingerprints.
    anchors: ComparisonAnchors,
    /// [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] What changed since the last
    /// render took it.
    changes: StoreChanges,
}

impl CorpusStore {
    /// Takes the corpus loop's finished flat vectors as this store's
    /// body. The vectors are already in canonical order and exact-sized
    /// ([PERF-FLUTTER-TODO-MEMORY]); `files` presizes the entry list,
    /// which the change pass appends to.
    pub(super) fn from_flat_parts(
        entries: Vec<StoreEntry>,
        fingerprints: Vec<Fingerprint>,
        (signatures, slot_codes): (Vec<SignatureSegment>, SlotCodes),
    ) -> Self {
        Self {
            entries,
            fingerprints,
            signatures,
            slot_codes,
            anchors: ComparisonAnchors::default(),
            changes: StoreChanges::default(),
        }
    }

    /// [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] Hands over everything changed since the last
    /// call, starting a fresh record.
    pub(super) fn take_changes(&mut self) -> StoreChanges {
        std::mem::take(&mut self.changes)
    }

    /// Whether a change is waiting for a render to take it.
    pub(super) fn has_pending_changes(&self) -> bool {
        !self.changes.touched.is_empty()
    }

    /// Every live file's span of the flat records, in record order.
    pub(super) fn spans(&self) -> Vec<FileSpan> {
        let mut offset = 0_usize;
        self.entries
            .iter()
            .map(|entry| {
                let span = FileSpan {
                    file_id: entry.file_id,
                    offset,
                    count: entry.fingerprint_count,
                };
                offset = offset.saturating_add(entry.fingerprint_count);
                span
            })
            .collect()
    }

    /// This generation's exact-copy anchors ([VSIX-PAIR-COMPARE]).
    pub(super) fn anchors(&self) -> &ComparisonAnchors {
        &self.anchors
    }

    /// Forgets the anchors when the language policy changes.
    pub(super) fn forget_anchors(&mut self) {
        self.anchors.forget();
    }

    /// Inserts — or, for a live file, replaces — `file_id`'s records,
    /// keeping the flat storage in ascending sort-key order. The 1:1
    /// fingerprint/signature binding holds by construction because both
    /// splice from the same [`CachedFile`] at the same offset.
    pub(super) fn upsert(
        &mut self,
        file_id: FileId,
        path_key: PathBuf,
        cached: crate::fpcache::CachedFile,
    ) {
        self.anchors.forget();
        self.sweep_slot_codes();
        let _replaced = self.remove(file_id);
        let _new = self.changes.touched.insert(file_id);
        let position = self
            .entries
            .partition_point(|entry| entry.sort_key() < (&path_key, file_id));
        let offset = self.record_offset(position);
        // The normalised tree is dropped here — the store holds no
        // trees ([PERF-FLUTTER-TODO-MEMORY]); measurement stages
        // re-materialise from sources.
        let crate::fpcache::CachedFile {
            tree: _tree,
            fingerprints,
            signatures,
            facts: _facts,
        } = cached;
        let entry = StoreEntry {
            file_id,
            path_key,
            fingerprint_count: fingerprints.len(),
        };
        self.fingerprints.reserve_exact(fingerprints.len());
        drop(self.fingerprints.splice(offset..offset, fingerprints));
        reclaim_vec_slack(&mut self.fingerprints);
        // An incremental upsert splices into the segment its offset
        // touches; only an empty store opens a fresh one.
        self.splice_signatures(offset, &signatures);
        self.entries.insert(position, entry);
    }

    /// Flat record offset where `min_retired_path`'s sort position begins.
    /// Every index `< retired_prefix_end` belonged to an untouched file sorting
    /// strictly before every retired record in the previous corpus.
    pub(super) fn retired_prefix_end(&self, min_retired_path: Option<&Path>) -> usize {
        let Some(limit) = min_retired_path else {
            return self.fingerprints.len();
        };
        self.entries
            .iter()
            .take_while(|entry| entry.path_key.as_path() < limit)
            .fold(0_usize, |total, entry| {
                total.saturating_add(entry.fingerprint_count)
            })
    }

    /// Removes `file_id`'s records, closing its span in every flat
    /// vector. Returns whether the file was present.
    pub(super) fn remove(&mut self, file_id: FileId) -> bool {
        self.anchors.forget();
        let Some(position) = self.position_of(file_id) else {
            return false;
        };
        let offset = self.record_offset(position);
        let (count, retired_path) = self.entries.get(position).map_or((0, None), |entry| {
            (entry.fingerprint_count, Some(entry.path_key.clone()))
        });
        if let Some(path) = retired_path {
            self.changes.note_retired_path(&path);
        }
        let span = offset..offset.saturating_add(count);
        self.retire(file_id, span.clone());
        drop(self.fingerprints.drain(span));
        reclaim_vec_slack(&mut self.fingerprints);
        self.drain_signatures(offset, count);
        let _entry = self.entries.remove(position);
        reclaim_vec_slack(&mut self.entries);
        true
    }

    /// Records the keys of `file_id`'s records in `span` before they go.
    fn retire(&mut self, file_id: FileId, span: std::ops::Range<usize>) {
        let mut changes = std::mem::take(&mut self.changes);
        let signatures = self.signatures();
        for index in span {
            if let Some(fingerprint) = self.fingerprints.get(index) {
                changes.retire(file_id, fingerprint, signatures.get(index));
            }
        }
        self.changes = changes;
    }

    /// Every live fingerprint, flat, in path order.
    pub(super) fn fingerprints(&self) -> &[Fingerprint] {
        &self.fingerprints
    }

    /// The signature population as an indexed view over the segments.
    /// The view borrows this store.
    pub(super) fn signatures(&self) -> crate::lsh::SignatureIndex<'_> {
        crate::lsh::SignatureIndex::from_stored(&self.signatures)
    }

    /// Drops `count` signatures at flat `offset` — a contiguous run
    /// inside one segment, because a file's records never straddle
    /// segments.
    /// A segment left empty is dropped with its allocation: a file that
    /// sorted past every other one owned a whole segment, and keeping the
    /// empty shell leaked its capacity once per such file that ever left
    /// ([LIVE-SCHEDULER-HEAP-STEADY]).
    fn drain_signatures(&mut self, offset: usize, count: usize) {
        if let Some((segment, within)) = self.segment_mut_holding(offset) {
            segment.drain(within..within.saturating_add(count));
        }
        self.signatures.retain(|segment| !segment.is_empty());
        reclaim_vec_slack(&mut self.signatures);
    }

    /// The segment containing flat `offset`, and the offset within it.
    /// A file's records are contiguous inside one segment — upserts and
    /// removals always land on file boundaries.
    fn segment_mut_holding(&mut self, offset: usize) -> Option<(&mut SignatureSegment, usize)> {
        let mut cursor = 0_usize;
        for segment in &mut self.signatures {
            let end = cursor.saturating_add(segment.len());
            if offset < end {
                return Some((segment, offset.saturating_sub(cursor)));
            }
            cursor = end;
        }
        None
    }

    /// Total fingerprints across every live file.
    pub(super) fn fingerprint_count(&self) -> usize {
        self.fingerprints.len()
    }

    /// Splices a file's signatures at the flat `offset`. A file's
    /// records are contiguous inside one segment (upserts always land
    /// on file boundaries), so the owning segment reserves exact room
    /// and splices in place — never doubling a multi-hundred-MiB shard
    /// on a small edit ([LIVE-SCHEDULER-HEAP-STEADY]).
    fn splice_signatures(&mut self, offset: usize, incoming: &[Signature]) {
        if incoming.is_empty() {
            return;
        }
        let mut codes = std::mem::take(&mut self.slot_codes);
        match self.segment_mut_taking(offset) {
            Some((segment, within)) => segment.splice(within, &mut codes, incoming),
            None => self
                .signatures
                .push(SignatureSegment::from_signatures(&mut codes, incoming)),
        }
        codes.shrink_to_fit();
        self.slot_codes = codes;
    }

    /// Forgets the slot codes no live signature uses, once edits have added
    /// enough of them ([LSH-SIGNATURE-SLOT-CODES]). Never while a change
    /// waits for its render: the retired band keys it holds are in the
    /// codes of now.
    fn sweep_slot_codes(&mut self) {
        if self.has_pending_changes() || !self.slot_codes.has_outgrown() {
            return;
        }
        let mut live = self.slot_codes.unmarked();
        self.signatures
            .iter()
            .for_each(|segment| segment.mark(&mut live));
        let recoding = self.slot_codes.sweep(&live);
        self.signatures
            .iter_mut()
            .for_each(|segment| segment.recode(&recoding));
    }

    /// The segment an insertion at flat `offset` joins, and the offset
    /// within it: the earliest one the offset touches, its end included.
    /// A file on a segment boundary therefore always rejoins the same
    /// segment, and the last file never opens one of its own, so which
    /// segments exist follows the files held and never the order they
    /// were edited in: a segment per edit order would each pool its own
    /// copy of signatures the others share ([LSH-SIGNATURE-INTERN],
    /// [LIVE-SCHEDULER-HEAP-STEADY]). `None` only when no segment exists.
    fn segment_mut_taking(&mut self, offset: usize) -> Option<(&mut SignatureSegment, usize)> {
        let mut cursor = 0_usize;
        for segment in &mut self.signatures {
            let end = cursor.saturating_add(segment.len());
            if offset <= end {
                return Some((segment, offset.saturating_sub(cursor)));
            }
            cursor = end;
        }
        None
    }

    /// Entry position of `file_id`, if the file is live.
    fn position_of(&self, file_id: FileId) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.file_id == file_id)
    }

    /// Index of `position`'s first record in the flat vectors: the sum
    /// of every earlier entry's span. The append position — the common
    /// case when a full pass feeds files already in ascending order —
    /// is answered without walking the entries.
    fn record_offset(&self, position: usize) -> usize {
        if position == self.entries.len() {
            return self.fingerprints.len();
        }
        self.entries
            .iter()
            .take(position)
            .fold(0_usize, |total, entry| {
                total.saturating_add(entry.fingerprint_count)
            })
    }
}

/// Workspace-relative sort key for a live file ([PIPELINE-DETERMINISM]).
/// Falls back to the absolute path for a file outside the scan root —
/// a function of workspace state, never of registration history.
pub(super) fn relative_path_key(path: &Path, root: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

#[cfg(test)]
#[path = "store_segment_tests.rs"]
mod segment_tests;

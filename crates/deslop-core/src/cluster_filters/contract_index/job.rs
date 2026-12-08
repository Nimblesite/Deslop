//! Cooperative parallel builder for one language's [`ContractIndex`]
//! ([CLONE-NOISE-POLYMORPHIC-CONTRACT], #700/#616).
//!
//! Every worker thread reaching `ParseCache::contracts` joins in claiming
//! file chunks without holding a map mutex across file parses or nesting a
//! second `rayon::ThreadPool::scope` inside already-busy pool workers.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Condvar, Mutex, PoisonError,
    },
};

use super::{extract_file_declarers, ContractIndex, DeclarerRow, CONTRACT_CHUNK_FILES};
use crate::{cluster_filters::snippets::ParseCache, state::FileId};

/// Cooperative parallel build handle for one language's [`ContractIndex`].
pub(in super::super) struct ContractBuildJob {
    /// Sorted file ids belonging to this language.
    files: Vec<FileId>,
    /// Next chunk index to claim across cooperating workers.
    next_chunk: AtomicUsize,
    /// Shared per-chunk rows, countdown, and published index.
    state: Mutex<ContractBuildState>,
    /// Wakes late arrivals once the final chunk publishes the finished index.
    ready: Condvar,
}

/// Synchronised build progress for one [`ContractBuildJob`].
struct ContractBuildState {
    /// Unfinished chunks remaining before the index can be merged.
    remaining: usize,
    /// Extracted declarer rows per chunk index (deterministic merge order).
    chunk_rows: Vec<Vec<DeclarerRow>>,
    /// Published index once all chunks finish.
    finished: Option<Arc<ContractIndex>>,
}

impl ContractBuildJob {
    /// Opens a cooperative build job over sorted `files`.
    pub(in super::super) fn new(files: Vec<FileId>) -> Self {
        let total_chunks = files.len().div_ceil(CONTRACT_CHUNK_FILES);
        let finished = (total_chunks == 0).then(|| Arc::new(ContractIndex::empty()));
        Self {
            files,
            next_chunk: AtomicUsize::new(0),
            state: Mutex::new(ContractBuildState {
                remaining: total_chunks,
                chunk_rows: vec![Vec::new(); total_chunks],
                finished,
            }),
            ready: Condvar::new(),
        }
    }

    /// Helps drain remaining file chunks in parallel, then returns the finished
    /// index once every chunk is merged in deterministic `FileId` order.
    pub(in super::super) fn help_and_wait(
        &self,
        sources: &HashMap<FileId, Vec<u8>>,
        language: &'static str,
        cache: &ParseCache,
    ) -> Arc<ContractIndex> {
        loop {
            let chunk_idx = self.next_chunk.fetch_add(1, Ordering::AcqRel);
            let start = chunk_idx.saturating_mul(CONTRACT_CHUNK_FILES);
            let Some(slice) = self.files.get(start..) else {
                break;
            };
            let chunk = slice.get(..CONTRACT_CHUNK_FILES).unwrap_or(slice);
            let rows = extract_chunk_declarers(chunk, sources, language, cache);
            if let Some(done) = self.complete_chunk(chunk_idx, rows) {
                return done;
            }
        }
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(done) = guard.finished.as_ref() {
                return Arc::clone(done);
            }
            guard = self
                .ready
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Records one completed chunk and publishes the merged index on the last one.
    fn complete_chunk(
        &self,
        chunk_idx: usize,
        rows: Vec<DeclarerRow>,
    ) -> Option<Arc<ContractIndex>> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = guard.chunk_rows.get_mut(chunk_idx) {
            *slot = rows;
        }
        guard.remaining = guard.remaining.saturating_sub(1);
        if guard.remaining != 0 {
            return None;
        }
        let all_rows = std::mem::take(&mut guard.chunk_rows);
        let built = Arc::new(ContractIndex::from_chunks(all_rows));
        guard.finished = Some(Arc::clone(&built));
        drop(guard);
        self.ready.notify_all();
        Some(built)
    }
}

/// Extracts declarer rows for every file in `chunk`.
fn extract_chunk_declarers(
    chunk: &[FileId],
    sources: &HashMap<FileId, Vec<u8>>,
    language: &'static str,
    cache: &ParseCache,
) -> Vec<DeclarerRow> {
    chunk
        .iter()
        .filter_map(|&file_id| sources.get(&file_id).map(|src| (file_id, src.as_slice())))
        .flat_map(|(file_id, source)| extract_file_declarers(file_id, source, language, cache))
        .collect()
}

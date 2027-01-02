//! Cooperative parallel builder for one language's [`ContractIndex`]
//! ([CLONE-NOISE-POLYMORPHIC-CONTRACT]).
//!
//! Every worker reaching `ParseCache::contracts` claims chunks of the
//! language's sorted files, reads their declarers without holding a lock,
//! and files the rows into that chunk's slot. The index is published only
//! once every slot holds rows: completion is a property of the slots, not
//! of how many claims were made, so no claim can publish an index missing
//! a chunk that is still being read.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Condvar, Mutex, PoisonError,
    },
};

use super::{extract_file_declarers, ContractIndex, DeclarerRow};
use crate::{
    cluster_filters::snippets::{locked, ParseCache},
    state::FileId,
};

/// Files read per claimed chunk.
const CONTRACT_CHUNK_FILES: usize = 16;

/// Cooperative parallel build handle for one language's [`ContractIndex`].
pub(in super::super) struct ContractBuildJob {
    /// Sorted file ids belonging to this language.
    files: Vec<FileId>,
    /// Claim counter; a claim at or past the chunk count claims nothing.
    next_claim: AtomicUsize,
    /// Filled chunk slots and the published index.
    progress: Mutex<BuildProgress>,
    /// Wakes waiting workers once the index is published.
    published: Condvar,
}

/// Synchronised progress of one [`ContractBuildJob`].
struct BuildProgress {
    /// Rows per chunk, in chunk order; `None` until that chunk is read.
    slots: Vec<Option<Vec<DeclarerRow>>>,
    /// Slots holding rows.
    filled: usize,
    /// The merged index, once every slot is filled.
    index: Option<Arc<ContractIndex>>,
}

impl ContractBuildJob {
    /// Opens a build job over the language's sorted `files`.
    pub(in super::super) fn new(files: Vec<FileId>) -> Self {
        let chunk_count = files.len().div_ceil(CONTRACT_CHUNK_FILES);
        let index = (chunk_count == 0).then(|| Arc::new(ContractIndex::empty()));
        Self {
            files,
            next_claim: AtomicUsize::new(0),
            progress: Mutex::new(BuildProgress {
                slots: vec![None; chunk_count],
                filled: 0,
                index,
            }),
            published: Condvar::new(),
        }
    }

    /// Reads unclaimed chunks until none remain, then returns the index
    /// once every chunk — including those other workers hold — is filed.
    pub(in super::super) fn help_and_wait(
        &self,
        sources: &HashMap<FileId, Vec<u8>>,
        language: &'static str,
        cache: &ParseCache,
    ) -> Arc<ContractIndex> {
        while let Some((chunk, files)) = self.claim() {
            let rows = files
                .iter()
                .filter_map(|file_id| sources.get(file_id).map(|source| (*file_id, source)))
                .flat_map(|(file_id, source)| {
                    extract_file_declarers(file_id, source, language, cache)
                })
                .collect();
            self.file_rows(chunk, rows);
        }
        self.wait_for_index()
    }

    /// Claims the next unread chunk, or `None` once every chunk is claimed.
    fn claim(&self) -> Option<(usize, &[FileId])> {
        let chunk = self.next_claim.fetch_add(1, Ordering::Relaxed);
        let range = self.chunk_range(chunk)?;
        self.files.get(range).map(|files| (chunk, files))
    }

    /// The file range of `chunk`, or `None` past the last chunk.
    fn chunk_range(&self, chunk: usize) -> Option<Range<usize>> {
        let start = chunk.checked_mul(CONTRACT_CHUNK_FILES)?;
        let end = self
            .files
            .len()
            .min(start.saturating_add(CONTRACT_CHUNK_FILES));
        (start < end).then_some(start..end)
    }

    /// Files one chunk's rows; the worker filling the last slot publishes.
    fn file_rows(&self, chunk: usize, rows: Vec<DeclarerRow>) {
        let mut progress = locked(&self.progress);
        let newly_filled = progress
            .slots
            .get_mut(chunk)
            .is_some_and(|slot| slot.replace(rows).is_none());
        progress.filled = progress.filled.saturating_add(usize::from(newly_filled));
        if progress.filled != progress.slots.len() || progress.index.is_some() {
            return;
        }
        let rows = std::mem::take(&mut progress.slots)
            .into_iter()
            .flatten()
            .collect();
        progress.index = Some(Arc::new(ContractIndex::from_chunks(rows)));
        drop(progress);
        self.published.notify_all();
    }

    /// Blocks until the index is published and returns it.
    fn wait_for_index(&self) -> Arc<ContractIndex> {
        let mut progress = locked(&self.progress);
        loop {
            if let Some(index) = &progress.index {
                return Arc::clone(index);
            }
            progress = self
                .published
                .wait(progress)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Arc};

    use super::ContractBuildJob;
    use crate::{cluster_filters::snippets::ParseCache, state::FileRegistry};

    fn build_and_verify_reuse(
        job: &ContractBuildJob,
        sources: &HashMap<crate::state::FileId, Vec<u8>>,
    ) -> Arc<crate::cluster_filters::contract_index::ContractIndex> {
        let cache = ParseCache::new();
        let first = job.help_and_wait(sources, "python", &cache);
        let second = job.help_and_wait(sources, "python", &cache);
        assert!(Arc::ptr_eq(&first, &second));
        first
    }

    #[test]
    fn empty_job_publishes_empty_index_immediately() {
        let job = ContractBuildJob::new(Vec::new());
        let first = build_and_verify_reuse(&job, &HashMap::new());
        assert!(!first.declares(&[b"Base".to_vec()], b"work"));
    }

    #[test]
    fn single_file_job_publishes_once_and_reuses_fast_path() {
        let mut registry = FileRegistry::new();
        let file_id = registry.register("base.py".into());
        let sources = HashMap::from([(
            file_id,
            b"class Base:\n    def record_entry(self):\n        pass\n".to_vec(),
        )]);
        let job = ContractBuildJob::new(vec![file_id]);
        let first = build_and_verify_reuse(&job, &sources);
        assert!(first.declares(&[b"Base".to_vec()], b"record_entry"));
        assert!(!first.declares(&[b"Base".to_vec()], b"other"));
    }
}

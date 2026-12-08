//! Cooperative parallel builder for one language's [`ContractIndex`]
//! ([CLONE-NOISE-POLYMORPHIC-CONTRACT]).
//!
//! QUARANTINED. The builder that lived here let every arriving worker
//! claim 16-file chunks off one counter and published the merged index
//! when a countdown of unfinished chunks reached zero. A claim one past
//! the last chunk was still counted as a finished chunk whenever the
//! language's file count was an exact multiple of 16 (the slice starting
//! at `len` exists and is empty), so the index was published while a
//! real chunk was still being read — without that chunk's types. Every
//! contract declared in the missing files then answered "not declared",
//! the polymorphic-signature filter stopped recognising interface
//! implementations, and they were reported as duplicates: false
//! positives on MediatR (160 C# files) and serde (208 Rust files).

use std::{collections::HashMap, sync::Arc};

use super::ContractIndex;
use crate::{cluster_filters::snippets::ParseCache, state::FileId};

/// Cooperative parallel build handle for one language's [`ContractIndex`].
pub(in super::super) struct ContractBuildJob;

impl ContractBuildJob {
    /// Opens a build job over the language's files.
    pub(in super::super) fn new(files: Vec<FileId>) -> Self {
        drop(files);
        Self
    }

    /// Quarantined: see the module documentation.
    pub(in super::super) fn help_and_wait(
        &self,
        _sources: &HashMap<FileId, Vec<u8>>,
        _language: &'static str,
        _cache: &ParseCache,
    ) -> Arc<ContractIndex> {
        #[allow(clippy::panic)]
        {
            panic!(
                "accuracy quarantine [CLONE-NOISE-POLYMORPHIC-CONTRACT]: the cooperative \
                 contract-index build published an incomplete index when a language had an \
                 exact multiple of 16 files, so interface implementations were reported as \
                 duplicates; it is removed until a fresh implementation replaces it"
            )
        }
    }
}

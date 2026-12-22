//! [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] The pairs the last render kept, carried into the
//! next live pass so an edit re-pairs only the buckets it touched.
//!
//! The ledger holds keys and source bits only, never candidates: a
//! candidate is rebuilt from its endpoints, which is pure. It is dropped
//! whenever the comparison space changes shape (a config or ignore-rule
//! reload), and never built while embeddings or the cross-language audit
//! add pairs no bucket explains; those passes pair the whole corpus.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use super::{
    verdicts::{CarriedVerdicts, Verdicts},
    PipelineSession,
};
use crate::{
    cluster_filters::CarriedNoiseCache,
    fingerprint::Fingerprint,
    lsh::{BandCollisionSource, SignatureIndex},
    pair::{
        candidate_pairs_after_edit, sourced_candidate_pairs, CandidatePair, EditedCorpus,
        EditedPairs, RetiredKeys, SourcedKey, SourcedPairs,
    },
    state::FileId,
};

/// One live file's span of the flat records.
#[derive(Debug, Clone, Copy)]
pub(super) struct FileSpan {
    /// The file.
    pub(super) file_id: FileId,
    /// Index of its first record.
    pub(super) offset: usize,
    /// Its record count.
    pub(super) count: usize,
}

/// What the store changed since the last render took its changes.
#[derive(Debug, Default)]
pub(super) struct StoreChanges {
    /// Files whose records were replaced, added or removed.
    pub(super) touched: HashSet<FileId>,
    /// Keys of the records removed.
    pub(super) retired: RetiredKeys,
    /// Lexicographically smallest workspace-relative path of any removed/replaced file.
    pub(super) min_retired_path: Option<PathBuf>,
}

impl StoreChanges {
    /// Records the workspace-relative path of a file whose records are being retired.
    pub(super) fn note_retired_path(&mut self, path: &Path) {
        if self
            .min_retired_path
            .as_deref()
            .is_none_or(|current| path < current)
        {
            self.min_retired_path = Some(path.to_path_buf());
        }
    }

    /// Records one removed record of `file_id`.
    pub(super) fn retire(
        &mut self,
        file_id: FileId,
        fingerprint: &Fingerprint,
        signature: Option<crate::lsh::StoredSignature<'_>>,
    ) {
        let _new = self.touched.insert(file_id);
        self.retired.retire(fingerprint, signature);
    }
}

/// The kept pairs of one render, in that render's record layout.
#[derive(Debug, Default)]
pub(super) struct PairLedger {
    /// The layout the pair indices refer to.
    spans: Vec<FileSpan>,
    /// Kept pairs with their source bits, sorted.
    pairs: Vec<SourcedKey>,
    /// Per-pair measurements of the render that kept these pairs.
    verdicts: Verdicts,
    /// Carried noise-split, noise-filter, and generated-banner verdicts (#616).
    noise_cache: Option<CarriedNoiseCache>,
}

impl PairLedger {
    /// The ledger of `pairs` in layout `spans`.
    fn new(spans: Vec<FileSpan>, pairs: &[CandidatePair], sources: &[u64]) -> Self {
        Self {
            spans,
            pairs: pairs
                .iter()
                .zip(sources)
                .map(|(pair, source)| (pair.left, pair.right, *source))
                .collect(),
            verdicts: Verdicts::default(),
            noise_cache: None,
        }
    }

    /// This ledger with the render's per-pair measurements; a render
    /// that recorded none leaves the next pass nothing to reuse.
    pub(super) fn with_verdicts(self, verdicts: Option<Verdicts>) -> Self {
        Self {
            verdicts: verdicts.unwrap_or_default(),
            ..self
        }
    }

    /// Attaches the render's carried noise and banner cache for the next edit (#616).
    pub(super) fn with_noise_cache(self, noise_cache: Option<CarriedNoiseCache>) -> Self {
        Self {
            noise_cache,
            ..self
        }
    }

    /// The pairs, per-pair measurements, and carried noise cache for unchanged
    /// files, re-indexed into layout `now`.
    fn carry(
        self,
        now: &[FileSpan],
        changed: &HashSet<FileId>,
    ) -> (Vec<SourcedKey>, Verdicts, Option<CarriedNoiseCache>) {
        let offsets: HashMap<FileId, usize> =
            now.iter().map(|span| (span.file_id, span.offset)).collect();
        let spans = self.spans;
        let remap = move |index: usize| {
            let span = locate(&spans, index)?;
            let offset = offsets
                .get(&span.file_id)
                .filter(|_| !changed.contains(&span.file_id))?;
            Some(offset.saturating_add(index.saturating_sub(span.offset)))
        };
        let pairs = self
            .pairs
            .iter()
            .filter_map(|&(left, right, source)| Some((remap(left)?, remap(right)?, source)))
            .collect();
        (pairs, self.verdicts.remapped(&remap), self.noise_cache)
    }
}

/// The span holding record `index`.
fn locate(spans: &[FileSpan], index: usize) -> Option<&FileSpan> {
    let position = spans.partition_point(|span| span.offset.saturating_add(span.count) <= index);
    spans.get(position).filter(|span| span.offset <= index)
}

/// The kept pairs of one live pass, the ledger the next pass carries,
/// and how many records were fed to pairing.
pub(super) struct LivePairs {
    /// The kept candidates in key order.
    pub(super) pairs: Vec<CandidatePair>,
    /// The ledger for the next pass.
    pub(super) ledger: PairLedger,
    /// Records whose pairs were (re)computed.
    pub(super) fed: usize,
    /// The previous render's per-pair verdicts, when this pass may reuse them.
    pub(super) carried: Option<CarriedVerdicts>,
    /// The previous render's carried noise and banner verdicts (#616).
    pub(super) carried_noise: Option<CarriedNoiseCache>,
}

impl PipelineSession {
    /// [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] Pairs the corpus: from the previous ledger and
    /// the store's changes when there is one, else from scratch.
    pub(super) fn live_pairs(
        &self,
        previous: Option<PairLedger>,
        changes: &StoreChanges,
        signatures: &SignatureIndex<'_>,
    ) -> Result<LivePairs, crate::CoreError> {
        let spans = self.store.spans();
        let Some(previous) = previous else {
            return Ok(self.live_pairs_from_scratch(spans, signatures));
        };
        let (carried_pairs, verdicts, carried_noise) = previous.carry(&spans, &changes.touched);
        let EditedPairs {
            sourced,
            fed,
            unsettled,
        } = self.pairs_after_edit(carried_pairs, changes, signatures)?;
        let ledger = PairLedger::new(spans, &sourced.pairs, &sourced.sources);
        let carried = CarriedVerdicts::new(
            verdicts,
            changes.touched.clone(),
            unsettled,
            self.store.fingerprints(),
        );
        Ok(LivePairs {
            pairs: sourced.pairs,
            ledger,
            fed,
            carried: Some(carried),
            carried_noise,
        })
    }

    /// The cold build of a session that takes edits: every bucket
    /// paired, nothing carried.
    fn live_pairs_from_scratch(
        &self,
        spans: Vec<FileSpan>,
        signatures: &SignatureIndex<'_>,
    ) -> LivePairs {
        let (sourced, fed) = self.pairs_from_scratch(signatures);
        let ledger = PairLedger::new(spans, &sourced.pairs, &sourced.sources);
        LivePairs {
            pairs: sourced.pairs,
            ledger,
            fed,
            carried: None,
            carried_noise: None,
        }
    }

    /// Every bucket paired, with source bits.
    fn pairs_from_scratch(&self, signatures: &SignatureIndex<'_>) -> (SourcedPairs, usize) {
        let lsh = BandCollisionSource::new(signatures);
        let fingerprints = self.store.fingerprints();
        let sourced = sourced_candidate_pairs(fingerprints, signatures, &lsh, &self.file_languages);
        (sourced, signatures.len())
    }

    /// The dirty buckets re-paired over the carried pairs.
    fn pairs_after_edit(
        &self,
        carried: Vec<SourcedKey>,
        changes: &StoreChanges,
        signatures: &SignatureIndex<'_>,
    ) -> Result<EditedPairs, crate::CoreError> {
        let corpus = EditedCorpus {
            fingerprints: self.store.fingerprints(),
            signatures,
            file_languages: &self.file_languages,
            changed: &changes.touched,
            retired: &changes.retired,
            retired_prefix_end: self
                .store
                .retired_prefix_end(changes.min_retired_path.as_deref()),
        };
        candidate_pairs_after_edit(&corpus, carried)
    }

    /// Pairs the whole corpus under the language policy, embedding and
    /// cross-language pairs included.
    pub(super) fn whole_corpus_pairs(
        &self,
        signatures: &crate::lsh::SignatureIndex<'_>,
        trees: Option<&dyn crate::ast::TreeSource>,
        embedding_outcome: &crate::pipeline::embedding_pass::EmbeddingOutcome,
    ) -> Vec<crate::pair::CandidatePair> {
        let fingerprints = self.store.fingerprints();
        let cross_language_signatures = trees.map(|trees| {
            crate::pipeline::signatures::build_cross_language_signatures(
                fingerprints,
                trees,
                &self.file_languages,
            )
        });
        tracing::debug!(
            signatures = signatures.len(),
            "streaming LSH band collisions"
        );
        crate::pair::candidate_pairs_for_language_policy(
            fingerprints,
            signatures,
            &BandCollisionSource::new(signatures),
            &embedding_outcome.pairs,
            cross_language_signatures.as_deref(),
            &self.file_languages,
            self.exclusion.allows_cross_language_comparison(),
        )
    }
}

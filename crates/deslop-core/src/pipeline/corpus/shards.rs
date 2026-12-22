//! Per-file processing and the cold-path sharded build
//! ([PERF-FLUTTER-TODO-CORPUS]): workers own disjoint ordered slices of
//! the file list and the main thread merges the shards back in order,
//! so the corpus output is identical for any worker count
//! (`cold_corpus_is_identical_for_any_worker_count`). Split from the
//! parent module, which owns corpus assembly and the cache path.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    time::Instant,
};

use super::{
    add_cache_stats, fingerprint_cache_for, load_or_parse_file, log_corpus_progress,
    parser_for_language, read_source, CorpusBuildState, FingerprintCorpus,
};
use crate::{
    boilerplate::collect_import_boilerplate_ranges,
    discover::DiscoveredFile,
    error::CoreError,
    fingerprint::Fingerprint,
    fpcache::{FingerprintCache, LiveBlobs},
    lang::LanguageParser,
    lsh::{SegmentBuilder, Signature, SignatureSegment, SlotCodes},
    pipeline::config::PipelineConfig,
    report::CacheStats,
    source_facts::SourceFacts,
    state::FileId,
};

/// The serial (incremental) path: cache reads and writes share mutable
/// state, so one file at a time, each folded in before the next is read.
pub(super) fn serial_file_work(
    ordered: &[&DiscoveredFile],
    parsers: &[Box<dyn LanguageParser>],
    cache_base: &std::path::Path,
    config: &PipelineConfig<'_>,
    min_nodes_usize: usize,
    state: &mut PassState,
    target: &mut AbsorbTarget<'_>,
) -> Result<(), CoreError> {
    for (position, discovered) in ordered.iter().enumerate() {
        let work = process_or_skip(
            discovered,
            parsers,
            cache_base,
            config.incremental,
            config.min_nodes,
            min_nodes_usize,
            state,
        )?;
        if let Some((one, signatures)) = work {
            target.absorb(position, one);
            let codes = &mut target.corpus.slot_codes;
            let segment = SignatureSegment::from_signatures(codes, &signatures);
            target.corpus.signatures.push(segment);
        }
    }
    Ok(())
}

/// Everything the ordered merge folds each shard's records into.
pub(super) struct AbsorbTarget<'a> {
    /// The corpus under construction.
    pub(super) corpus: &'a mut FingerprintCorpus,
    /// Running fingerprint total for progress records.
    pub(super) fingerprints_running: usize,
    /// Files in the pass, for progress records.
    pub(super) files_total: usize,
    /// Pass start, for progress records.
    pub(super) started: Instant,
}

impl AbsorbTarget<'_> {
    /// Folds one file's products in, logging progress.
    fn absorb(&mut self, position: usize, work: FileWork) {
        self.fingerprints_running = self
            .fingerprints_running
            .saturating_add(work.fingerprints.len());
        let _previous = self.corpus.analysed.insert(work.file_id, work.facts);
        self.corpus
            .per_file
            .push((work.file_id, work.fingerprints.len()));
        self.corpus.boilerplate_ranges.extend(work.boilerplate);
        let _previous_source = self.corpus.sources.insert(work.file_id, work.source);
        log_corpus_progress(
            position,
            self.files_total,
            self.fingerprints_running,
            self.started,
        );
        self.corpus.fingerprints.extend(work.fingerprints);
    }

    /// Appends a shard's signatures — moved, never copied — in the corpus's
    /// own slot codes. One segment per shard keeps every `SignatureIndex`
    /// lookup's search tiny ([PERF-FLUTTER-TODO-MEMORY]), and merging the
    /// dictionaries in shard order gives the codes one serial pass would
    /// ([LSH-SIGNATURE-SLOT-CODES]).
    fn absorb_signatures(&mut self, mut segment: SignatureSegment, codes: &SlotCodes) {
        segment.recode(&self.corpus.slot_codes.absorb(codes));
        self.corpus.signatures.push(segment);
    }
}

/// One shard's products, in file order.
#[derive(Default)]
pub(super) struct ShardWork {
    /// Per-file records; `None` for a file that was not analysed.
    files: Vec<Option<FileWork>>,
    /// The shard's signatures, each distinct one once from the moment its
    /// file is parsed: a raw copy per record until the merge was the
    /// largest single spend of a corpus-scale build
    /// ([PERF-FLUTTER-TODO-MEMORY], [LSH-SIGNATURE-INTERN]).
    pub(super) signatures: SegmentBuilder,
    /// The dictionary this shard's signatures are coded by.
    pub(super) slot_codes: SlotCodes,
}

impl ShardWork {
    /// Adds the next file's products.
    pub(super) fn push(&mut self, work: Option<(FileWork, Vec<Signature>)>) {
        self.files.push(work.map(|(one, signatures)| {
            self.signatures.extend(&mut self.slot_codes, &signatures);
            one
        }));
    }
}

/// The cold-path sharded build: workers own disjoint ordered slices and
/// return their per-file records; the main thread then merges the
/// shards in order into corpus vectors pre-sized to the exact total, so
/// the merge never reallocates and each shard's records exist exactly
/// once at any moment ([PERF-FLUTTER-TODO-MEMORY]).
pub(super) fn parallel_file_work(
    ordered: &[&DiscoveredFile],
    parsers: &[Box<dyn LanguageParser>],
    cache_base: &std::path::Path,
    config: &PipelineConfig<'_>,
    state_out: &mut PassState,
    target: &mut AbsorbTarget<'_>,
    workers: usize,
) -> Result<(), CoreError> {
    let min_nodes_usize = usize::try_from(config.min_nodes).unwrap_or(usize::MAX);
    let shard_size = ordered.len().div_ceil(workers.max(1)).max(1);
    tracing::debug!(
        workers = ordered.len().div_ceil(shard_size),
        files = ordered.len(),
        "fingerprint_workers"
    );
    let incremental = config.incremental;
    let min_nodes_config = config.min_nodes;
    let (results, _states) = crate::shard::map_chunks(
        ordered.chunks(shard_size),
        workers,
        || (),
        |(), chunk| {
            let mut shard = ShardWork::default();
            // The cold path has no cache and no live-blob
            // retention, so this shard state stays empty.
            let mut state = PassState::default();
            for discovered in chunk {
                // A panicked parse worker must fail the build with CoreError::ParseFailed
                // carrying the actual language instead of unwinding into the LSP host.
                let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    process_or_skip(
                        discovered,
                        parsers,
                        cache_base,
                        incremental,
                        min_nodes_config,
                        min_nodes_usize,
                        &mut state,
                    )
                }));
                let work = match caught {
                    Ok(outcome) => outcome?,
                    Err(_) => {
                        return Err(CoreError::ParseFailed {
                            language: discovered.language,
                        });
                    }
                };
                shard.push(work);
            }
            Ok((shard, state))
        },
    )?;
    let mut shards: Vec<ShardWork> = Vec::with_capacity(results.len());
    for result in results {
        let (shard, state) = result?;
        shards.push(shard);
        state_out.build.absorb(&state.build);
        state_out.skipped.extend(state.skipped);
        add_cache_stats(&mut state_out.cache_stats, &state.cache_stats);
    }
    // Exact capacity for the flat fingerprint vector from the counted
    // records; signatures are per-shard segments and need no reserve.
    // The ordered merge moves each file's products in, one shard at a
    // time, freeing as it goes.
    let fingerprint_total: usize = shards
        .iter()
        .flat_map(|shard| &shard.files)
        .map(|work| work.as_ref().map_or(0, |one| one.fingerprints.len()))
        .sum();
    target.corpus.fingerprints.reserve_exact(fingerprint_total);
    let mut position = 0_usize;
    for shard in shards {
        for work in shard.files {
            if let Some(one) = work {
                target.absorb(position, one);
            }
            position = position.saturating_add(1);
        }
        target.absorb_signatures(shard.signatures.finish(), &shard.slot_codes);
    }
    Ok(())
}

/// One processed file's products, before they merge into the corpus.
pub(super) struct FileWork {
    /// The file's id.
    file_id: FileId,
    /// Its source bytes (moved into `sources` on absorb).
    source: Vec<u8>,
    /// Boilerplate-filtered fingerprints.
    fingerprints: Vec<Fingerprint>,
    /// Import/prologue boilerplate ranges.
    boilerplate: Vec<crate::boilerplate::BoilerplateRange>,
    /// Code lines and the generator banner.
    facts: SourceFacts,
}

/// The mutable state a file-processing pass accumulates: build
/// counters, cache statistics, live-blob retention, and the per-language
/// cache handles. Bundled so the pass functions carry one `&mut`
/// instead of four.
#[derive(Default)]
pub(super) struct PassState {
    /// Per-language incremental caches, opened on first use.
    pub(super) caches: HashMap<&'static str, FingerprintCache>,
    /// Corpus-build counters and timers.
    pub(super) build: CorpusBuildState,
    /// Incremental cache hit/miss counters.
    pub(super) cache_stats: CacheStats,
    /// Live blob retention (incremental builds only).
    pub(super) blobs: LiveBlobs,
    /// [LANG-CAND-OSPREY-UNPARSED] Files that cannot be analysed, with why.
    pub(super) skipped: BTreeMap<PathBuf, String>,
}

/// [LANG-CAND-OSPREY-UNPARSED] The reason a file that cannot be analysed is
/// skipped, or the error back when the failure is not about that one file.
/// Shared by the batch corpus loop and the live session
/// ([`super::super::session`]) so one broken file never costs the rest of the
/// scan or the long-lived server. Logs only the language — never a path,
/// per the project logging rules.
///
/// # Errors
///
/// Returns `error` unchanged unless it is [`CoreError::AstTooDeep`] or
/// [`CoreError::ParseFailed`].
pub fn skip_reason(error: CoreError) -> Result<String, CoreError> {
    match &error {
        CoreError::AstTooDeep { language, .. } | CoreError::ParseFailed { language } => {
            tracing::warn!(language, %error, "skipping file that cannot be analysed");
            Ok(error.to_string())
        }
        _ => Err(error),
    }
}

/// [`process_one_file`], recording a file that cannot be analysed instead of
/// failing the pass over it ([LANG-CAND-OSPREY-UNPARSED]).
fn process_or_skip(
    discovered: &DiscoveredFile,
    parsers: &[Box<dyn LanguageParser>],
    cache_base: &std::path::Path,
    incremental: bool,
    min_nodes_config: u32,
    min_nodes: usize,
    state: &mut PassState,
) -> Result<Option<(FileWork, Vec<Signature>)>, CoreError> {
    process_one_file(
        discovered,
        parsers,
        cache_base,
        incremental,
        min_nodes_config,
        min_nodes,
        state,
    )
    .or_else(|error| {
        let _previous = state
            .skipped
            .insert(discovered.path.clone(), skip_reason(error)?);
        Ok(None)
    })
}

/// Reads, parses, and folds one file, returning its products and one
/// signature per fingerprint, or `None`
/// when it has no parser registered. The incremental cache participates
/// only on incremental builds (the cold path passes `None`).
fn process_one_file(
    discovered: &DiscoveredFile,
    parsers: &[Box<dyn LanguageParser>],
    cache_base: &std::path::Path,
    incremental: bool,
    min_nodes_config: u32,
    min_nodes: usize,
    state: &mut PassState,
) -> Result<Option<(FileWork, Vec<Signature>)>, CoreError> {
    let Some(parser) = parser_for_language(parsers, discovered.language) else {
        return Ok(None);
    };
    let read_started = Instant::now();
    let source = read_source(&discovered.path)?;
    state.build.stats.add_read(read_started.elapsed());
    if incremental {
        state.blobs.record(discovered.language, &source);
    }
    let cache = if incremental {
        Some(fingerprint_cache_for(
            &mut state.caches,
            cache_base,
            discovered.language,
            min_nodes_config,
        ))
    } else {
        None
    }
    .flatten();
    let processed = load_or_parse_file(
        cache,
        parser,
        &source,
        discovered.file_id,
        min_nodes,
        &mut state.cache_stats,
        &mut state.build,
    )?;
    let boilerplate = collect_import_boilerplate_ranges(&processed.tree, discovered.language);
    let crate::fpcache::CachedFile {
        tree: _tree,
        fingerprints,
        signatures,
        facts,
    } = processed;
    let work = FileWork {
        file_id: discovered.file_id,
        source,
        fingerprints,
        boilerplate,
        facts,
    };
    Ok(Some((work, signatures)))
}

#[cfg(test)]
mod tests;

//! Mutation methods for [`super::PipelineSession`].
//!
//! Handles apply-one-change, drop-path, boilerplate replacement, language
//! resolution, path canonicalisation, and pipeline config construction.
//! All methods are `pub(super)` — they are called only from `session/mod.rs`.

#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
};

use super::{
    super::{
        config::{EmbeddingSettings, PipelineConfig},
        corpus::{parse_one_file, parser_for_language, skip_reason, CorpusBuildState},
        open_buffers::{canonicalise_path, OpenBuffers},
    },
    PipelineSession,
};
use crate::{
    boilerplate::collect_import_boilerplate_ranges,
    discover::{discover_files, discover_files_in, DiscoveredFile},
    error::CoreError,
    report::CacheStats,
    state::FileId,
};

/// Whether a change pass altered the analysed corpus
/// ([LIVE-SCHEDULER-NOOP]).
///
/// A pass that touches no analysed file cannot change the report, so the
/// whole LSH → embedding → pair → cluster → rank → render chain downstream
/// of it is pure waste and is skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CorpusEffect {
    /// At least one analysed file was added, replaced, or dropped.
    Mutated,
    /// No analysed file was touched; the previous report still holds.
    Untouched,
}

impl CorpusEffect {
    /// Folds two effects together — any mutation wins.
    pub(super) const fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Untouched, Self::Untouched) => Self::Untouched,
            _ => Self::Mutated,
        }
    }

    /// Lifts "did this touch anything?" into an effect.
    pub(super) const fn from_touched(touched: bool) -> Self {
        if touched {
            Self::Mutated
        } else {
            Self::Untouched
        }
    }
}

/// Excess boilerplate-range slots tolerated before shrinking back to live
/// length ([LIVE-SCHEDULER-HEAP-STEADY]).
const BOILERPLATE_SLACK_LIMIT: usize = 16;

/// Reclaims excess hash-table and vector capacity after files leave the
/// session ([LIVE-SCHEDULER-HEAP-STEADY]).
fn shrink_boilerplate_excess(ranges: &mut Vec<crate::boilerplate::BoilerplateRange>) {
    let ceiling = ranges
        .len()
        .saturating_mul(2)
        .saturating_add(BOILERPLATE_SLACK_LIMIT);
    if ranges.capacity() > ceiling {
        ranges.shrink_to_fit();
    }
}

/// [LIVE-OPEN-BUFFERS] Disk and editor sources form one inventory in stable path order.
fn source_paths(files: &[DiscoveredFile], buffers: &OpenBuffers) -> BTreeSet<PathBuf> {
    files
        .iter()
        .map(|file| file.path.as_path())
        .chain(buffers.paths())
        .map(Path::to_path_buf)
        .collect()
}

/// Records any language whose corpus-wide contract facts changed (#616).
fn record_contract_change(
    dirty: &mut HashSet<&'static str>,
    tracking: bool,
    before: Option<(&'static str, &[u8])>,
    after: Option<(&'static str, &[u8])>,
) {
    if tracking {
        dirty.extend(crate::cluster_filters::contract_languages_changed(
            before, after,
        ));
    }
}

impl PipelineSession {
    /// Applies one changed path: delete, update, or add. Reports whether
    /// the corpus actually moved, so a pass made entirely of paths the
    /// gates below reject can skip the re-render. The source comes from
    /// `buffers` for files an editor holds open ([LIVE-OPEN-BUFFERS]).
    pub(super) fn apply_one_change(
        &mut self,
        path: &Path,
        stats: &mut CacheStats,
        embedding: &EmbeddingSettings<'_>,
        buffers: &OpenBuffers,
    ) -> Result<CorpusEffect, CoreError> {
        let absolute = self.canonicalise_reference(path);
        if !absolute.exists() && !buffers.contains(&absolute) {
            // [LIVE-OPEN-BUFFERS] A removed directory can still contain open editor sources.
            self.ignore_matcher.remove_subtree(&absolute);
            let present = source_paths(&[], buffers);
            return Ok(self.drop_absent_descendants(&absolute, &present));
        }
        // [LIVE-WATCHER-DIRECTORIES] Alias notifications cannot widen the workspace corpus.
        if !absolute.starts_with(&self.root) {
            return Ok(CorpusEffect::Untouched);
        }
        if absolute.is_dir() {
            return self.reconcile_directory(&absolute, stats, embedding, buffers);
        }
        let Some(fallback) = self.language_for(&absolute) else {
            return Ok(CorpusEffect::Untouched);
        };
        // Defaults and ignore rules prune before metadata or source is read.
        if self.exclusion.is_excluded(&absolute, None) || self.ignore_matcher.is_ignored(&absolute)
        {
            return Ok(self.drop_path(&absolute));
        }
        let language = crate::discover::resolve_language(
            &absolute,
            &buffers.read(&absolute)?.bytes,
            fallback,
            &self.osprey_projects,
        )?;
        // Both gates evict, not just skip: a path the corpus already holds
        // must leave it the moment it becomes inadmissible, so an inflated
        // corpus self-heals instead of needing a restart.
        if self.exclusion.is_excluded(&absolute, Some(language)) {
            return Ok(self.drop_path(&absolute));
        }
        let Some(parser) = parser_for_language(&self.parsers, language) else {
            return Ok(CorpusEffect::Untouched);
        };
        let held = self.file_id_for(&absolute);
        let file_id = held.unwrap_or_else(|| self.registry.register(absolute.clone()));
        let config = self.pipeline_config_with_mode(embedding);
        let mut build_stats = CorpusBuildState::default();
        let (mut cached, source) = match parse_one_file(
            file_id,
            &absolute,
            parser,
            &config,
            stats,
            &mut build_stats,
            buffers,
        ) {
            Ok(parsed) => parsed,
            // [LANG-CAND-OSPREY-UNPARSED] A file that cannot be analysed,
            // including one mid-edit, must not take down the long-lived
            // server: drop it, name it, and keep serving.
            Err(error) => {
                if held.is_none() {
                    let _released = self.registry.release(file_id);
                }
                return Ok(self.skip_path(absolute, skip_reason(error)?));
            }
        };
        let _recovered = self.skipped_files.remove(&absolute);
        if self
            .sources
            .get(&file_id)
            .is_some_and(|previous| previous == &source)
            && self.file_languages.get(&file_id).copied() == Some(language)
        {
            tracing::info!(
                source_bytes = source.len(),
                fingerprints = cached.fingerprints.len(),
                "live change skipped; source bytes unchanged"
            );
            return Ok(CorpusEffect::Untouched);
        }
        tracing::debug!(
            fingerprints = cached.fingerprints.len(),
            signatures_built = build_stats.stats.signatures_built,
            signatures_reused = build_stats.stats.signatures_reused,
            "live change spliced into corpus",
        );
        let ranges = collect_import_boilerplate_ranges(&cached.tree, language);
        self.replace_boilerplate_ranges(file_id, ranges);
        let _previous = self
            .analysed
            .insert(file_id, std::mem::take(&mut cached.facts));
        let path_key = super::store::relative_path_key(&absolute, &self.root);
        self.store.upsert(file_id, path_key, cached);
        let prev_source = self.sources.insert(file_id, source);
        let _prev_path = self.live_paths.insert(file_id, absolute);
        let prev_lang = self.file_languages.insert(file_id, language);
        let after = self.sources.get(&file_id).map(|b| (language, b.as_slice()));
        record_contract_change(
            &mut self.dirty_contract_languages,
            self.pair_ledger.is_some(),
            prev_lang.zip(prev_source.as_deref()),
            after,
        );
        self.files_analysed = self.live_paths.len();
        Ok(CorpusEffect::Mutated)
    }

    /// [LIVE-WATCHER-DIRECTORIES] Reconciles a directory when individual events may be missing.
    fn reconcile_directory(
        &mut self,
        directory: &Path,
        stats: &mut CacheStats,
        embedding: &EmbeddingSettings<'_>,
        buffers: &OpenBuffers,
    ) -> Result<CorpusEffect, CoreError> {
        if !self.prepare_directory(directory)? {
            return Ok(self.drop_subtree(directory));
        }
        let discovered = discover_files_in(
            &self.root,
            directory,
            &self.extension_to_language,
            &self.exclusion,
        )?;
        self.osprey_projects = discovered.projects;
        self.apply_directory_files(directory, &discovered.files, stats, embedding, buffers)
    }

    /// Reloads root policy for overflow recovery and refreshes only admitted subtrees.
    fn prepare_directory(&mut self, directory: &Path) -> Result<bool, CoreError> {
        if directory == self.root {
            self.reload_exclusion()?;
        }
        let admitted = !self.exclusion.is_excluded(directory, None)
            && !self.ignore_matcher.is_ignored(directory);
        if admitted && directory != self.root {
            self.ignore_matcher
                .refresh_subtree(directory, &self.exclusion)?;
        }
        Ok(admitted)
    }

    /// Applies the complete scoped inventory, including removals and unchanged empty files.
    fn apply_directory_files(
        &mut self,
        directory: &Path,
        files: &[DiscoveredFile],
        stats: &mut CacheStats,
        embedding: &EmbeddingSettings<'_>,
        buffers: &OpenBuffers,
    ) -> Result<CorpusEffect, CoreError> {
        let present = source_paths(files, buffers)
            .into_iter()
            .filter(|path| path.starts_with(directory))
            .collect();
        let initial = self
            .drop_absent_descendants(directory, &present)
            .merge(CorpusEffect::from_touched(directory == self.root));
        present.iter().try_fold(initial, |effect, path| {
            self.apply_one_change(path, stats, embedding, buffers)
                .map(|changed| effect.merge(changed))
        })
    }

    /// [LANG-CAND-OSPREY-UNPARSED] Moves `absolute` out of the corpus and onto
    /// the skip list. Re-saving a file that stays broken for the same reason
    /// changes nothing.
    fn skip_path(&mut self, absolute: PathBuf, reason: String) -> CorpusEffect {
        if self.skipped_files.get(&absolute) == Some(&reason) {
            return CorpusEffect::Untouched;
        }
        let _evicted = self.drop_path(&absolute);
        let _previous = self.skipped_files.insert(absolute, reason);
        CorpusEffect::Mutated
    }

    /// [LANG-CAND-OSPREY-UNPARSED] Every tracked file at or under `prefix`,
    /// analysed or skipped.
    fn tracked_descendants(&self, prefix: &Path) -> Vec<PathBuf> {
        let skipped = self
            .skipped_files
            .keys()
            .filter(|path| path.starts_with(prefix))
            .cloned();
        self.live_paths
            .descendants(prefix)
            .into_iter()
            .chain(skipped)
            .collect()
    }

    /// [LIVE-WATCHER-RESCAN] Evicts only indexed members absent from the reconciled subtree.
    fn drop_absent_descendants(
        &mut self,
        directory: &Path,
        present: &BTreeSet<PathBuf>,
    ) -> CorpusEffect {
        self.tracked_descendants(directory)
            .iter()
            .filter(|path| !present.contains(*path))
            .fold(CorpusEffect::Untouched, |effect, path| {
                effect.merge(self.drop_path(path))
            })
    }

    /// Reloads `.deslop.toml` and re-evaluates the existing corpus
    /// against it: drops files the new `exclude` patterns now match
    /// and re-discovers files a removed pattern re-admits
    /// ([LIVE-CONFIG-LIVE]). A malformed config is logged and
    /// the prior exclusion is kept — a typo never bricks the daemon.
    pub(super) fn refresh_exclusion(
        &mut self,
        stats: &mut CacheStats,
        embedding: &EmbeddingSettings<'_>,
        buffers: &OpenBuffers,
    ) -> Result<(), CoreError> {
        if let Err(error) = self.reload_exclusion() {
            tracing::warn!(
                %error,
                "deslop_toml_reload_failed; keeping prior exclusion config",
            );
            return Ok(());
        }
        self.osprey_projects =
            crate::lang::osprey_selection::OspreyProjects::load(&self.root, &self.exclusion);
        let dropped = self.drop_newly_excluded();
        let added = self.apply_newly_included(stats, embedding, buffers)?;
        tracing::info!(dropped, added, "deslop_toml_reloaded corpus re-evaluated");
        Ok(())
    }

    /// Drops every live file the reloaded exclusion config — or the
    /// rebuilt ignore matcher — now matches, so a `.deslop.toml` or
    /// `.gitignore` edit evicts exactly what a fresh discovery would
    /// prune (ignore-rule parity #287). Returns the number of dropped
    /// paths.
    fn drop_newly_excluded(&mut self) -> usize {
        let doomed: Vec<PathBuf> = self
            .live_paths
            .iter()
            .filter_map(|(file_id, path)| {
                let language = self.file_languages.get(file_id).copied();
                let excluded = self.exclusion.is_excluded(path, language)
                    || self.ignore_matcher.is_ignored(path);
                excluded.then(|| path.clone())
            })
            .collect();
        for path in &doomed {
            let _effect = self.drop_path(path);
        }
        let exclusion = &self.exclusion;
        let ignore_matcher = &self.ignore_matcher;
        self.skipped_files.retain(|path, _| {
            !exclusion.is_excluded(path, None) && !ignore_matcher.is_ignored(path)
        });
        doomed.len()
    }

    /// Re-runs discovery and applies every path the reloaded exclusion
    /// config re-admits but the corpus does not yet contain. Returns
    /// the number of newly-applied paths.
    fn apply_newly_included(
        &mut self,
        stats: &mut CacheStats,
        embedding: &EmbeddingSettings<'_>,
        buffers: &OpenBuffers,
    ) -> Result<usize, CoreError> {
        let discovery = discover_files(&self.root, &self.extension_to_language, &self.exclusion)?;
        let known: HashSet<PathBuf> = self.live_paths.values().cloned().collect();
        let paths = source_paths(&discovery.files, buffers);
        let fresh = paths.iter().filter(|path| !known.contains(*path)).count();
        for path in &paths {
            let _effect = self.apply_one_change(path, stats, embedding, buffers)?;
        }
        Ok(fresh)
    }

    /// Evicts every live file at or under `prefix`. A directory removal
    /// reports only the directory path (no source extension, matching no
    /// live leaf), so the session must drop each registered descendant
    /// to keep the report in sync ([LIVE-WATCHER]). Component-wise
    /// [`Path::starts_with`] means a removed `pkg` never evicts a
    /// sibling `pkg_twin`. The prefix is reflexive, so an exact-leaf
    /// deletion drops just that file. Reuses [`Self::drop_path`] per
    /// match so all maps, boilerplate ranges, and `files_analysed` stay
    /// consistent. Reports whether anything was actually evicted — a
    /// removal event for a path the corpus never held leaves it
    /// [`CorpusEffect::Untouched`].
    pub(super) fn drop_subtree(&mut self, prefix: &Path) -> CorpusEffect {
        self.ignore_matcher.remove_subtree(prefix);
        let doomed = self.tracked_descendants(prefix);
        doomed.iter().fold(CorpusEffect::Untouched, |effect, path| {
            effect.merge(self.drop_path(path))
        })
    }

    /// Removes a path from every in-memory map, reporting whether it was
    /// present to begin with.
    pub(super) fn drop_path(&mut self, absolute: &Path) -> CorpusEffect {
        let was_skipped = self.skipped_files.remove(absolute).is_some();
        let Some(file_id) = self.live_paths.file_id(absolute) else {
            return CorpusEffect::from_touched(was_skipped);
        };
        let _removed_path = self.live_paths.remove(file_id);
        let _released = self.registry.release(file_id);
        let _removed_records = self.store.remove(file_id);
        let removed_source = self.sources.remove(&file_id);
        let removed_lang = self.file_languages.remove(&file_id);
        record_contract_change(
            &mut self.dirty_contract_languages,
            self.pair_ledger.is_some(),
            removed_lang.zip(removed_source.as_deref()),
            None,
        );
        let _removed_lines = self.analysed.remove(&file_id);
        self.boilerplate_ranges
            .retain(|range| range.file_id != file_id);
        self.reclaim_map_slack();
        self.files_analysed = self.live_paths.len();
        CorpusEffect::Mutated
    }

    /// Reclaims excess hash-table and vector capacity after files leave the
    /// session ([LIVE-SCHEDULER-HEAP-STEADY]).
    fn reclaim_map_slack(&mut self) {
        crate::state::shrink_map_excess(&mut self.sources);
        crate::state::shrink_map_excess(&mut self.file_languages);
        crate::state::shrink_map_excess(&mut self.analysed);
        shrink_boilerplate_excess(&mut self.boilerplate_ranges);
    }

    /// Replaces all remembered boilerplate ranges for one live file.
    pub(super) fn replace_boilerplate_ranges(
        &mut self,
        file_id: FileId,
        ranges: Vec<crate::boilerplate::BoilerplateRange>,
    ) {
        self.boilerplate_ranges
            .retain(|range| range.file_id != file_id);
        self.boilerplate_ranges.extend(ranges);
    }

    /// Returns the registered language id that claims `path`, if any.
    pub(super) fn language_for(&self, path: &Path) -> Option<&'static str> {
        let extension = path
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .map(str::to_lowercase)?;
        self.extension_to_language.get(&extension).copied()
    }

    /// Resolves `path` against `self.root` and canonicalises symlinks so macOS
    /// `/var` vs `/private/var` watcher paths match the registry ([#141 MCP-SAFETY]).
    /// Missing leaves canonicalise their parent so deletions still hit the registry.
    pub(super) fn canonicalise_reference(&self, path: &Path) -> PathBuf {
        let joined = crate::paths::absolute_under(&self.root, path);
        canonicalise_path(&joined, |candidate| std::fs::canonicalize(candidate))
    }

    /// Builds a [`PipelineConfig`] snapshot for a pass that does not
    /// need the embedding provider — the parse-only cache-consulting
    /// path in [`parse_one_file`].
    pub(super) fn pipeline_config_with_mode<'a>(
        &self,
        embedding: &EmbeddingSettings<'a>,
    ) -> PipelineConfig<'a> {
        self.pipeline_config(EmbeddingSettings {
            mode: embedding.mode,
            provider: embedding.provider,
            batch_yield: embedding.batch_yield,
            progress: embedding.progress,
        })
    }

    /// Builds a [`PipelineConfig`] that owns the provider reference
    /// and is suitable for [`crate::pipeline::embedding_pass::run_embedding_pass`].
    pub(super) fn pipeline_config<'a>(
        &self,
        embedding: EmbeddingSettings<'a>,
    ) -> PipelineConfig<'a> {
        PipelineConfig {
            root: self.root.clone(),
            min_nodes: self.min_nodes,
            config_path: self.config_path.clone(),
            embedding,
            incremental: self.effective_incremental(),
        }
    }
}

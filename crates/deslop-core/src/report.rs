//! Canonical mass-only report assembly ([REPORT-CONTEXT-CLUSTER]).

use std::{collections::HashMap, hash::BuildHasher, path::Path, time::Instant};

use crate::{
    boilerplate::BoilerplateRange,
    cluster::Cluster,
    cluster_filters::{noise_workers, NOISE_CHUNK_CLUSTERS},
    config::ExclusionConfig,
    fingerprint::Fingerprint,
    observe::elapsed_ms,
    report_boilerplate::build_boilerplate_hints,
    report_hide::{MemberFile, ReportHide},
    report_metrics::{compute_repo_metrics, AnalysedSources, MetricsInputs},
    report_render::{relative_to_scan_root, ReportSources},
    report_weight::rank_by_mass,
    state::{FileId, FileRegistry},
};

mod fold_fragment;
mod hidden;
mod hidden_meta;
use hidden::{
    absorb_shape_only_into_visible_clones, log_hidden_cluster, materialise_with_visibility,
    MaterialisedCluster, NOISE_TOTALS_RUN_STAGE,
};
pub use hidden_meta::{
    count_matching_hidden, effective_duplicate_filters, matches_duplicate_filter_fields,
    ranges_overlap, HiddenClusterMeta, HiddenOccurrence,
};

pub use crate::report_render::report_path;

/// The render-stage parse cache, re-exported where [`ReportInputs`]
/// carries it ([CLONE-NOISE-REPARSE-CACHE]).
pub use crate::cluster_filters::ParseCache;
pub use crate::wire_generated::{
    CacheStats, ContentMeasurement, EmbeddingProvenance, ExistingCopy, PairClassification,
    PairComparison, PairComparisonParams, PairEndpoint, PairEvidence, PairTextIdentity, Report,
    ReportCluster, ReportOccurrence, SkippedFile,
};

/// Default occurrence cap applied by [`Report::truncate_for_wire`].
pub const LIVE_WIRE_OCCURRENCE_CAP: usize = 100;

/// Canonical report schema documentation.
pub const SCHEMA_DOC: &str = include_str!("../../../docs/specs/REPORTING-CONTEXT.md");

/// Unlimited literal-finding cap until the literal detector supplies one.
const UNLIMITED_LITERAL_FINDINGS: usize = 0;

impl Report {
    /// Caps occurrence payloads without changing their authoritative totals.
    #[must_use]
    pub fn truncate_for_wire(mut self, cap: usize) -> Self {
        self.schema_doc.clear();
        for cluster in &mut self.clusters {
            if cluster.occurrences.len() > cap {
                cluster.occurrences.truncate(cap);
                cluster.occurrences_truncated = true;
            }
        }
        self
    }
}

/// Returns the authoritative total occurrence count.
#[must_use]
pub fn occurrence_count(cluster: &ReportCluster) -> usize {
    cluster.occurrences_total.max(cluster.occurrences.len())
}

/// Language id reported for a cluster that has no occurrence.
const UNKNOWN_LANGUAGE: &str = "unknown";

/// Language id of a cluster's canonical (first) occurrence, or
/// `"unknown"` when it has none.
#[must_use]
pub fn canonical_language(cluster: &ReportCluster) -> &str {
    cluster
        .occurrences
        .first()
        .map_or(UNKNOWN_LANGUAGE, |occurrence| occurrence.language.as_str())
}

/// Counts distinct visible paths in one cluster.
#[must_use]
pub fn distinct_visible_path_count(cluster: &ReportCluster) -> usize {
    cluster
        .occurrences
        .iter()
        .filter(|occurrence| !occurrence.hidden)
        .map(|occurrence| &occurrence.path)
        .collect::<std::collections::HashSet<_>>()
        .len()
}

/// Inputs accepted by [`render_report_with_hidden`].
#[derive(Debug)]
pub struct ReportInputs<'a, S: BuildHasher> {
    /// Final closure components.
    pub clusters: &'a [Cluster],
    /// The shape families the clusters were admitted out of, indexed by
    /// [`Cluster::shape_family`] ([CLONE-NOISE-VERBATIM-SUBGROUP-FAMILY]).
    pub shape_families: &'a [Vec<Fingerprint>],
    /// Registry resolving file identities to paths.
    pub registry: &'a FileRegistry,
    /// Language id by file.
    pub file_languages: &'a HashMap<FileId, &'static str, S>,
    /// Number of analysed files.
    pub files_analysed: usize,
    /// [LANG-CAND-OSPREY-UNPARSED] Files left out because they cannot be
    /// analysed, in path order.
    pub files_skipped: Vec<SkippedFile>,
    /// Configured subtree node floor.
    pub min_nodes: u32,
    /// Absolute scan root.
    pub scan_root: &'a Path,
    /// Exclusion and report-hide policy.
    pub exclusion: &'a ExclusionConfig,
    /// Embedding provider provenance.
    pub embedding_provenance: Option<EmbeddingProvenance>,
    /// Incremental-cache telemetry.
    pub cache_stats: CacheStats,
    /// Source bytes by file.
    pub sources: &'a HashMap<FileId, Vec<u8>>,
    /// Analysed lines by file.
    pub analysed: &'a AnalysedSources,
    /// Suppressed import/prologue ranges.
    pub boilerplate_ranges: &'a [BoilerplateRange],
    /// Verified diff scope.
    pub diff: Option<&'a crate::diff_scope::DiffScope>,
    /// Shared parse cache for the render-stage noise checks
    /// ([CLONE-NOISE-REPARSE-CACHE]).
    pub parse_cache: &'a ParseCache,
}

/// [PERF-FLUTTER-TODO-REPORT] Materialises every cluster with its
/// visibility decision across worker threads sharing one parse cache,
/// scheduling clusters in minimum-member-file locality order so the
/// bounded CST LRU stays hot while returning results in exact input order.
fn materialise_all<S: BuildHasher + Sync>(
    inputs: &ReportInputs<'_, S>,
    report_sources: &ReportSources,
    hide: &ReportHide<'_>,
) -> Result<Vec<MaterialisedCluster>, crate::CoreError> {
    let mut order: Vec<usize> = (0..inputs.clusters.len()).collect();
    order.sort_by_key(|&idx| {
        inputs
            .clusters
            .get(idx)
            .and_then(|cluster| cluster.members.iter().map(|member| member.file_id).min())
    });
    let (chunks, _states) = crate::shard::map_chunks(
        order.chunks(NOISE_CHUNK_CLUSTERS),
        noise_workers(order.len()),
        || (),
        |(), chunk: &[usize]| {
            chunk
                .iter()
                .filter_map(|&idx| {
                    inputs.clusters.get(idx).map(|cluster| {
                        (
                            idx,
                            materialise_with_visibility(cluster, inputs, report_sources, hide),
                        )
                    })
                })
                .collect::<Vec<(usize, MaterialisedCluster)>>()
        },
    )?;
    let mut slots: Vec<Option<MaterialisedCluster>> =
        (0..inputs.clusters.len()).map(|_| None).collect();
    crate::shard::fill_slots(&mut slots, chunks.into_iter().flatten());
    collect_complete_slots("report_materialise", slots)
}

/// Unwraps every slot in order, returning [`crate::CoreError::IncompleteShardedStage`]
/// rather than silently dropping a missing entry and misaligning later zips.
pub(crate) fn collect_complete_slots<T>(
    stage: &'static str,
    slots: Vec<Option<T>>,
) -> Result<Vec<T>, crate::CoreError> {
    let expected = slots.len();
    let mut out = Vec::with_capacity(expected);
    for slot in slots {
        let Some(item) = slot else {
            return Err(crate::CoreError::IncompleteShardedStage {
                stage,
                expected,
                filled: out.len(),
            });
        };
        out.push(item);
    }
    Ok(out)
}

/// Converts closure components to the canonical report alongside compact
/// filterable metadata for hidden clone clusters ([MCP-TOOL-DUPLICATES]).
///
/// # Errors
///
/// Returns [`crate::CoreError::WorkerPool`] if the persistent worker pool
/// cannot be created.
pub fn render_report_with_hidden<S: BuildHasher + Sync>(
    inputs: ReportInputs<'_, S>,
) -> Result<(Report, Vec<HiddenClusterMeta>), crate::CoreError> {
    let started = Instant::now();
    let report_sources =
        ReportSources::with_paths(inputs.sources, inputs.registry, inputs.scan_root);
    let hide = ReportHide::new(inputs.exclusion, inputs.analysed);
    let mut materialised = materialise_all(&inputs, &report_sources, &hide)?;
    for (cluster, hidden, _) in &materialised {
        if *hidden {
            log_hidden_cluster(cluster, "noise or role gate");
        }
    }
    fold_fragment::hide_fragments_of_convicted_families(&inputs, &mut materialised);
    // Every render-stage noise check has now run: `cluster_visibility` in
    // the loop above and the fragment pass are the only render-stage
    // callers of the noise filters. Without this the render stage's
    // convictions were recorded into the shared counters and discarded
    // unread ([PERF-FLUTTER-TODO-OBSERVABILITY]).
    inputs.parse_cache.log_noise_totals(NOISE_TOTALS_RUN_STAGE);
    absorb_shape_only_into_visible_clones(inputs.clusters, &mut materialised);
    let visible_internal: Vec<&Cluster> = inputs
        .clusters
        .iter()
        .zip(&materialised)
        .filter_map(|(cluster, (_, hidden, _))| (!hidden).then_some(cluster))
        .collect();
    let hidden_clusters: Vec<HiddenClusterMeta> = materialised
        .iter()
        .filter(|(cluster, hidden, _)| *hidden && cluster.kind.is_clone())
        .map(|(cluster, _, _)| HiddenClusterMeta::from_cluster(cluster))
        .collect();
    let clusters_hidden = hidden_clusters.len();
    let mut clusters: Vec<ReportCluster> = materialised
        .into_iter()
        .filter_map(|(cluster, hidden, _)| if hidden { None } else { Some(cluster) })
        .collect();
    rank_by_mass(&mut clusters);
    let mut metrics = compute_repo_metrics(&MetricsInputs {
        clusters: &visible_internal,
        line_indices: report_sources.line_indices(),
        registry: inputs.registry,
        hidden_files: &hide.hidden_files(analysed_files(&inputs)),
        analysed: inputs.analysed,
        scan_root: inputs.scan_root,
        diff: inputs.diff,
        total_include: inputs.exclusion.total_include(),
    });
    stamp_file_languages(&mut metrics.per_file, &inputs);
    if let Some(scope) = inputs.diff {
        crate::diff_scope::tag_clusters(&mut clusters, scope);
    }
    metrics.threshold = inputs
        .exclusion
        .resolve_threshold(metrics.duplication_percent);
    // [EXIT-CODES] Per-kind gates resolve beside the total's, from the
    // same config, so the live LSP/MCP render path and the CLI agree.
    for row in &mut metrics.per_kind {
        row.threshold = inputs
            .exclusion
            .resolve_kind_threshold(row.kind, row.duplication_percent);
    }
    let files_misread = misread_files(&inputs);
    let boilerplate_hints = build_boilerplate_hints(
        inputs.boilerplate_ranges,
        inputs.registry,
        inputs.scan_root,
        inputs.exclusion,
    );
    tracing::info!(
        stage = "report_build",
        visible_clusters = clusters.len(),
        clusters_hidden,
        highest_mass = clusters.first().map_or(0, |cluster| cluster.mass),
        elapsed_ms = elapsed_ms(started),
        "mass-ranked report built"
    );
    Ok((
        Report {
            tool_version: crate::version().to_owned(),
            min_nodes: inputs.min_nodes,
            files_analysed: inputs.files_analysed,
            files_misread,
            files_skipped: inputs.files_skipped,
            clusters_hidden,
            cache_stats: inputs.cache_stats,
            metrics,
            routing: inputs.exclusion.routing(),
            schema_doc: SCHEMA_DOC.to_owned(),
            boilerplate_hints,
            embedding_provenance: inputs.embedding_provenance,
            clusters,
            clusters_outside_diff: None,
            literal_findings: Vec::new(),
            literal_findings_total: 0,
            literal_findings_hidden: 0,
            literal_findings_capped: false,
            literal_max_findings: UNLIMITED_LITERAL_FINDINGS,
            analysed_buffers: None,
        },
        hidden_clusters,
    ))
}

/// Every analysed file, as the hide decision sees it.
fn analysed_files<'a, S: BuildHasher>(
    inputs: &'a ReportInputs<'_, S>,
) -> impl Iterator<Item = MemberFile<'a>> {
    inputs.analysed.keys().map(|file_id| MemberFile {
        id: *file_id,
        path: inputs.registry.path(*file_id),
        language: inputs.file_languages.get(file_id).copied().unwrap_or(""),
    })
}

/// [LANG-CAND-CPP-MISREAD] The analysed files the grammar could not fully
/// read, relative to the scan root and in path order.
fn misread_files<S: BuildHasher>(inputs: &ReportInputs<'_, S>) -> Vec<String> {
    let mut paths: Vec<String> = analysed_files(inputs)
        .filter(|file| {
            inputs
                .analysed
                .get(&file.id)
                .is_some_and(|facts| facts.misread)
        })
        .filter_map(|file| file.path)
        .map(|path| {
            path.strip_prefix(inputs.scan_root)
                .unwrap_or(path)
                .display()
                .to_string()
        })
        .collect();
    paths.sort_unstable();
    paths
}

/// [LANG-CAND-OSPREY] File labels follow the parser used by this generation.
fn stamp_file_languages<S: BuildHasher>(
    rows: &mut [crate::report_metrics::FileMetric],
    inputs: &ReportInputs<'_, S>,
) {
    let languages: HashMap<_, _> = inputs
        .file_languages
        .iter()
        .filter_map(|(id, language)| {
            let path = inputs.registry.path(*id)?;
            Some((relative_to_scan_root(path, inputs.scan_root), *language))
        })
        .collect();
    for row in rows {
        row.language = languages
            .get(&row.path)
            .map(|language| (*language).to_owned());
    }
}

#[cfg(test)]
mod slot_tests {
    use super::collect_complete_slots;
    use crate::CoreError;

    #[test]
    fn complete_slots_preserve_order() {
        let filled = collect_complete_slots("test_stage", vec![Some(10_usize), Some(20), Some(30)]);
        assert_eq!(filled.ok(), Some(vec![10, 20, 30]));
    }

    #[test]
    fn missing_slot_returns_incomplete_sharded_stage_error() {
        let outcome =
            collect_complete_slots("report_materialise", vec![Some(1_usize), None, Some(3)]);
        assert!(
            matches!(
                outcome,
                Err(CoreError::IncompleteShardedStage {
                    stage: "report_materialise",
                    expected: 3,
                    filled: 1,
                })
            ),
            "expected IncompleteShardedStage for missing slot, got {outcome:?}"
        );
    }
}

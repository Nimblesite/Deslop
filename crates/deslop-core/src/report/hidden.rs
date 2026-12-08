//! Visibility decisions for the rendered report.
//!
//! Every rule here removes a cluster the pipeline built, so each one is
//! a deliberate precision trade with a defect behind it — and a
//! duplicate that silently disappears is the hardest defect class to
//! notice. The rules run at report materialisation, after the noise
//! split: a component the split convicted and split apart reaches this
//! pass as its surviving byte-identical families, and a component the
//! split could not change is convicted here or survives. Every hidden
//! clone is counted in `clusters_hidden`; informational suppressions appear only in detailed telemetry.
//!
//! The mass-only wire carries no bucket and no cluster signal, so the
//! rules are keyed on facts the report still exposes: report-hide
//! visibility, the language-agnostic and per-language noise patterns
//! ([CLONE-NOISE-*]). The embedding role guard runs before closure.

use std::{collections::BTreeMap, hash::BuildHasher};

use super::{ReportCluster, ReportInputs};
use crate::{
    cluster::{file_set, holds_shape_only, Cluster},
    cluster_filters::{
        escapes_as_copy, is_noise_pattern, is_single_file_declaration_family, NoiseFilter,
        ParseCache,
    },
    report_hide::ReportHide,
    report_render::{cluster_to_report, ReportSources},
    state::FileId,
};

/// Noise-filter evaluation state recorded during `materialise_all` so
/// downstream passes never re-evaluate a hidden cluster's noise conviction.
#[derive(Clone, Copy)]
pub(crate) enum ConvictionState {
    /// Noise filters were skipped because every occurrence was report-hidden.
    Unchecked,
    /// Noise filters ran and produced this conviction (`None` = not noise).
    Evaluated(Option<NoiseFilter>),
}

/// Decides whether one cluster must be dropped from the ranked report.
///
/// The cheap test runs first: a cluster whose every occurrence sits in a
/// report-hidden path (e.g. all members in generated `*.g.dart` /
/// `*.freezed.dart` files) is dropped regardless of the expensive
/// re-parse checks below, so those are skipped. Without this a large
/// generated file is re-walked once per cluster only to be hidden anyway
/// ([CLONE-NOISE-REPARSE-CACHE]). The remaining rules:
/// - the shape family the cluster was admitted out of, when the
///   cluster alone is only a fragment of an idiom the filters would
///   convict whole ([CLONE-NOISE-VERBATIM-SUBGROUP-FAMILY]);
/// - the recognised noise families of [CLONE-NOISE-*] — struct-field
///   runs, match-dispatch tables, signature-only matches, literal
///   variation calls, constant tables, generated-suffix scaffolds and
///   every other shape-only pattern a filter convicts. Each filter
///   guards its own verbatim escape hatch, so a byte-identical copy
///   survives its filter.
///
/// Returns `(hidden, ConvictionState)` so downstream passes reuse the
/// evaluated conviction without re-running noise filters (#700).
pub(crate) fn cluster_visibility<S: BuildHasher>(
    cluster: &crate::cluster::Cluster,
    report_cluster: &ReportCluster,
    inputs: &ReportInputs<'_, S>,
    parse_cache: &ParseCache,
) -> (bool, ConvictionState) {
    let occurrences_all_hidden = !report_cluster.occurrences.is_empty()
        && report_cluster.occurrences.iter().all(|occ| occ.hidden);
    if occurrences_all_hidden {
        return (true, ConvictionState::Unchecked);
    }
    let conviction = noise_conviction(cluster, inputs, parse_cache);
    let hidden = conviction.is_some()
        || is_single_file_declaration_family(
            cluster,
            inputs.sources,
            inputs.file_languages,
            parse_cache,
        );
    (hidden, ConvictionState::Evaluated(conviction))
}

/// The noise filter that convicts `cluster`: its own members' pattern, or
/// the shape family it is a fragment of ([CLONE-NOISE-*]).
pub(super) fn noise_conviction<S: BuildHasher>(
    cluster: &crate::cluster::Cluster,
    inputs: &ReportInputs<'_, S>,
    parse_cache: &ParseCache,
) -> Option<NoiseFilter> {
    is_noise_pattern(
        &cluster.members,
        inputs.sources,
        inputs.file_languages,
        parse_cache,
    )
    .or_else(|| shape_family_conviction(cluster, inputs, parse_cache))
}

/// [CLONE-NOISE-VERBATIM-SUBGROUP-FAMILY] The filter convicting the shape
/// family the cluster was admitted out of, when the cluster is a fragment
/// of that idiom.
///
/// A byte-identical copy the escape hatch protects is never hidden this
/// way: a cluster whose occurrences share exact bytes, spanning two
/// files where the convicting filter demands it, is the copy the family
/// was split to protect.
fn shape_family_conviction<S: BuildHasher>(
    cluster: &crate::cluster::Cluster,
    inputs: &ReportInputs<'_, S>,
    parse_cache: &ParseCache,
) -> Option<NoiseFilter> {
    let index = cluster.shape_family?;
    let family = inputs.shape_families.get(index)?;
    let shapes = sorted_unique_hashes(&cluster.members);
    if count_same_shape_members(family, &shapes) <= cluster.members.len() {
        return None;
    }
    parse_cache
        .shape_family_verdict((index, shapes.clone()), || {
            let same_shape = same_shape_members(family, &shapes);
            is_noise_pattern(
                &same_shape,
                inputs.sources,
                inputs.file_languages,
                parse_cache,
            )
        })
        .filter(|filter| {
            !escapes_as_copy(
                &cluster.members,
                inputs.sources,
                *filter,
                inputs.file_languages,
                parse_cache,
            )
        })
}

/// Sorted, deduplicated Merkle hashes carried by `members`.
fn sorted_unique_hashes(members: &[crate::fingerprint::Fingerprint]) -> Vec<[u8; 32]> {
    let mut shapes: Vec<[u8; 32]> = members.iter().map(|member| member.hash).collect();
    shapes.sort_unstable();
    shapes.dedup();
    shapes
}

/// Counts `family` members whose Merkle hash sits in sorted `shapes`.
fn count_same_shape_members(
    family: &[crate::fingerprint::Fingerprint],
    shapes: &[[u8; 32]],
) -> usize {
    family
        .iter()
        .filter(|member| shapes.binary_search(&member.hash).is_ok())
        .count()
}

/// The members of a pre-gate family that share a shape with the admitted
/// cluster: the same normalised subtree, by Merkle hash. The pre-gate
/// closure also carries the containers and sub-windows rescued around
/// those shapes; a filter reading an ordered call sequence across mixed
/// depths sees no common header and convicts nothing, so the idiom's own
/// copies are what it is asked about ([CLONE-NOISE-VERBATIM-SUBGROUP-FAMILY]).
fn same_shape_members(
    family: &[crate::fingerprint::Fingerprint],
    shapes: &[[u8; 32]],
) -> Vec<crate::fingerprint::Fingerprint> {
    family
        .iter()
        .filter(|member| shapes.binary_search(&member.hash).is_ok())
        .cloned()
        .collect()
}

/// One materialised cluster alongside its visibility flag and noise conviction state.
pub(crate) type MaterialisedCluster = (ReportCluster, bool, ConvictionState);

/// Materialises one cluster and its visibility decision together, so
/// the metrics count exactly the clusters the report renders.
pub(crate) fn materialise_with_visibility<'a, S: BuildHasher>(
    cluster: &'a crate::cluster::Cluster,
    inputs: &ReportInputs<'_, S>,
    report_sources: &ReportSources<'a>,
    hide: &ReportHide<'_>,
) -> MaterialisedCluster {
    let report_cluster = cluster_to_report(
        cluster,
        inputs.registry,
        inputs.file_languages,
        inputs.scan_root,
        hide,
        report_sources,
    );
    let (hidden, conviction) =
        cluster_visibility(cluster, &report_cluster, inputs, inputs.parse_cache);
    (report_cluster, hidden, conviction)
}

/// The stage label stamped on the run-cumulative noise totals emitted
/// once every render-stage conviction has run.
pub(crate) const NOISE_TOTALS_RUN_STAGE: &str = "run_cumulative_after_report_render";

/// Writes one trace line per hidden cluster so the routing decision is
/// recoverable without re-running the pipeline.
pub(crate) fn log_hidden_cluster(cluster: &ReportCluster, why: &str) {
    let spans: Vec<String> = cluster
        .occurrences
        .iter()
        .map(|occurrence| format!("{}..{}", occurrence.start_byte, occurrence.end_byte))
        .collect();
    tracing::debug!(
        cluster = cluster.id.as_str(),
        kind = cluster.kind.wire_label(),
        occurrences = cluster.occurrences.len(),
        spans = spans.join(","),
        why,
        "cluster hidden from report",
    );
}

/// [PIPELINE-CLUSTER-SUBSUME] [CLONE-BUCKETS-STRUCTURAL-ONLY] Hides every
/// shape-only view a *visible* clone strictly encloses, with some of it in
/// each of the clone's copies: the clone already reports that code, read
/// wider. Clones and shape-only views are resolved in separate passes, so
/// this is where they meet, and it runs after the noise filters because
/// only a published view may absorb another: a clone the filters hide
/// releases what it would have absorbed (`type3_enclosing_method`,
/// `python_issue_100_kwargs_ctor`).
pub(crate) fn absorb_shape_only_into_visible_clones(
    clusters: &[Cluster],
    materialised: &mut [MaterialisedCluster],
) {
    let holders = visible_clones_by_file_set(clusters, materialised);
    for (cluster, (report, hidden, _)) in clusters.iter().zip(materialised.iter_mut()) {
        if *hidden || cluster.kind.is_clone() {
            continue;
        }
        let absorbed = holders
            .get(&file_set(&cluster.members))
            .is_some_and(|outers| outers.iter().any(|outer| holds_shape_only(outer, cluster)));
        if absorbed {
            *hidden = true;
            log_hidden_cluster(report, "shape-only view held by a visible clone");
        }
    }
}

/// Visible clones grouped by the exact set of files they name
/// ([PIPELINE-CLUSTER-SUBSUME-FILESET]): a view can only enclose a view
/// over its own files.
fn visible_clones_by_file_set<'a>(
    clusters: &'a [Cluster],
    materialised: &[MaterialisedCluster],
) -> BTreeMap<Vec<FileId>, Vec<&'a Cluster>> {
    clusters
        .iter()
        .zip(materialised)
        .filter(|(cluster, (_, hidden, _))| !hidden && cluster.kind.is_clone())
        .fold(BTreeMap::new(), |mut groups, (cluster, _)| {
            groups
                .entry(file_set(&cluster.members))
                .or_insert_with(Vec::new)
                .push(cluster);
            groups
        })
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, path::Path};

    use super::*;
    use crate::{
        ast::ByteRange, buckets::ClusterKind, config::ExclusionConfig, fingerprint::Fingerprint,
        report::CacheStats, report_metrics::AnalysedLines, state::FileRegistry,
    };

    /// Work-counter gate (#700): sibling clusters cut from the same shape
    /// family and Merkle hash must reuse that family's noise verdict instead
    /// of re-running `is_noise_pattern` over the whole family once per cluster.
    #[test]
    fn shape_family_conviction_memoises_per_family_and_shape_hashes() {
        const FAMILY_MEMBERS: usize = 24;
        const SIBLING_CLUSTERS: usize = 10;
        const SHARED_HASH: [u8; 32] = [7_u8; 32];
        let mut registry = FileRegistry::new();
        let mut sources = HashMap::new();
        let mut file_languages = HashMap::new();
        let mut family = Vec::with_capacity(FAMILY_MEMBERS);
        for idx in 0..FAMILY_MEMBERS {
            let file_id = registry.register(format!("member_{idx}.py").into());
            let bytes = format!("def fn_{idx}():\n    x = {idx} + 1\n    return x\n").into_bytes();
            let end = bytes.len();
            let _prev = sources.insert(file_id, bytes);
            let _lang = file_languages.insert(file_id, "python");
            family.push(Fingerprint {
                hash: SHARED_HASH,
                file_id,
                byte_range: ByteRange { start: 0, end },
                node_count: 16,
            });
        }
        let shape_families = vec![family.clone()];
        let clusters: Vec<Cluster> = family
            .as_chunks::<2>()
            .0
            .iter()
            .take(SIBLING_CLUSTERS)
            .enumerate()
            .map(|(idx, pair)| Cluster {
                id: format!("c{idx}"),
                members: pair.to_vec(),
                mass: 32,
                kind: ClusterKind::NearlyIdentical,
                shape_family: Some(0),
                fold_families: Vec::new(),
            })
            .collect();
        let parse_cache = ParseCache::new();
        let exclusion = ExclusionConfig::empty();
        let analysed_lines = AnalysedLines::default();
        let inputs = ReportInputs {
            clusters: &clusters,
            shape_families: &shape_families,
            registry: &registry,
            file_languages: &file_languages,
            files_analysed: FAMILY_MEMBERS,
            files_skipped: Vec::new(),
            min_nodes: 12,
            scan_root: Path::new("."),
            exclusion: &exclusion,
            parsers: &[],
            embedding_provenance: None,
            cache_stats: CacheStats::default(),
            sources: &sources,
            analysed_lines: &analysed_lines,
            boilerplate_ranges: &[],
            diff: None,
            parse_cache: &parse_cache,
        };
        for cluster in &clusters {
            assert_eq!(
                shape_family_conviction(cluster, &inputs, &parse_cache),
                None
            );
        }
        assert_eq!(
            parse_cache.noise_filter_calls(NoiseFilter::LiteralCalls),
            1,
            "ten sibling clusters from one shape family must evaluate the family once"
        );
    }
}

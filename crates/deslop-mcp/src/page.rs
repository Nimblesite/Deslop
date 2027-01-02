//! Paginated mass-only duplicate-cluster pages.

use deslop_core::{
    report::{canonical_language, occurrence_count, Report, ReportCluster},
    wire_generated::{
        ClusterSummary, DuplicateCluster, DuplicatesFilters, DuplicatesPage, OccurrenceSummary,
        RepoMetrics,
    },
};

#[cfg(test)]
mod tests;

mod filters;
use filters::{effective_filters, matches_filters};

mod continuation;
use continuation::is_truncated;
pub(crate) use continuation::page_info;

/// Explanation shared by occurrence-budget truncations.
const OCCURRENCE_LIMIT_REASON: &str = "max_occurrences omitted requested clusters or occurrences";
/// Cluster navigation and occurrence navigation have separate cursors.
const CONTINUE_ACTION: &str = "Use page.next_offset with the same filters for more clusters; use cluster-by-id for occurrences_truncated members.";

/// Page cursor and optional metrics detail.
#[derive(Debug, Clone, Copy)]
pub struct Pagination {
    /// Zero-based matched-cluster offset.
    pub offset: usize,
    /// Maximum returned clusters.
    pub limit: usize,
    /// Whether per-file metrics are included.
    pub include_per_file: bool,
}

/// Wire detail selected by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    /// Full cluster records with an occurrence budget.
    Full,
    /// Compact cluster summaries without occurrences.
    Summary,
}

/// Inputs that control a duplicates page.
#[derive(Debug, Clone, Copy)]
pub struct PageShape {
    /// Pagination cursor.
    pub pagination: Pagination,
    /// Summary or full rows.
    pub detail: Detail,
    /// Total occurrence budget for full rows.
    pub max_occurrences: usize,
}

/// Builds a mass-ranked duplicate page from already-scoped candidates.
#[must_use]
pub fn build_page(
    report: &Report,
    generation: u64,
    candidates: &[ReportCluster],
    clusters_hidden: usize,
    shape: PageShape,
    filters: &DuplicatesFilters,
) -> DuplicatesPage {
    let filters = effective_filters(report, filters);
    let matched: Vec<&ReportCluster> = candidates
        .iter()
        .filter(|cluster| matches_filters(&filters, cluster))
        .collect();
    let total_clusters = matched.len();
    let total_occurrences = matched
        .iter()
        .map(|cluster| occurrence_count(cluster))
        .sum();
    let clusters = selected_page(&matched, shape, filters.path_contains.as_deref());
    let page = page_info(
        shape.pagination.offset,
        shape.pagination.limit,
        clusters.len(),
        total_clusters,
    );
    let truncated = is_truncated(&clusters, &page, total_clusters);
    DuplicatesPage {
        tool_version: report.tool_version.clone(),
        generation,
        files_analysed: report.files_analysed,
        files_skipped: report.files_skipped.clone(),
        files_misread: report.files_misread.clone(),
        min_nodes: report.min_nodes,
        clusters_hidden,
        embedding_provenance: report.embedding_provenance.clone(),
        cache_stats: report.cache_stats,
        metrics: page_metrics(report, shape.pagination.include_per_file),
        total_clusters,
        total_occurrences,
        page,
        clusters,
        filters,
        truncated,
        truncated_reason: truncated.then(|| OCCURRENCE_LIMIT_REASON.to_owned()),
        next_action: truncated.then(|| CONTINUE_ACTION.to_owned()),
    }
}

/// Selects, projects, and budgets the requested page.
fn selected_page(
    matched: &[&ReportCluster],
    shape: PageShape,
    path_contains: Option<&str>,
) -> Vec<DuplicateCluster> {
    let start = shape.pagination.offset.min(matched.len());
    let end = start
        .saturating_add(shape.pagination.limit)
        .min(matched.len());
    let selected = matched.get(start..end).unwrap_or_default();
    match shape.detail {
        Detail::Summary => selected
            .iter()
            .map(|cluster| DuplicateCluster::Summary(cluster_summary(cluster, path_contains)))
            .collect(),
        Detail::Full => budgeted_full_rows(selected, shape.max_occurrences),
    }
}

/// Applies the total occurrence budget to full rows.
fn budgeted_full_rows(clusters: &[&ReportCluster], budget: usize) -> Vec<DuplicateCluster> {
    let mut used = 0_usize;
    clusters
        .iter()
        .map_while(|cluster| budget_cluster(cluster, budget, &mut used))
        .map(DuplicateCluster::Full)
        .collect()
}

/// Copies one cluster with at most the remaining occurrence budget.
fn budget_cluster(
    cluster: &ReportCluster,
    budget: usize,
    used: &mut usize,
) -> Option<ReportCluster> {
    if *used >= budget {
        return None;
    }
    let take = budget.saturating_sub(*used).min(cluster.occurrences.len());
    *used = used.saturating_add(take);
    Some(ReportCluster {
        id: cluster.id.clone(),
        rank: cluster.rank,
        severity: cluster.severity.clone(),
        kind: cluster.kind,
        mass: cluster.mass,
        canonical_node_count: cluster.canonical_node_count,
        occurrences: cluster.occurrences.iter().take(take).cloned().collect(),
        occurrences_total: occurrence_count(cluster),
        occurrence_count: cluster.occurrence_count,
        occurrences_truncated: cluster.occurrences_truncated || take < cluster.occurrences.len(),
        intersects_diff: cluster.intersects_diff,
        is_newly_introduced: cluster.is_newly_introduced,
    })
}

/// Removes large per-file metrics unless explicitly requested.
fn page_metrics(report: &Report, include_per_file: bool) -> RepoMetrics {
    let metrics = &report.metrics;
    if include_per_file {
        return metrics.clone();
    }
    RepoMetrics {
        analysed_loc: metrics.analysed_loc,
        duplicated_loc: metrics.duplicated_loc,
        duplication_percent: metrics.duplication_percent,
        clusters_total: metrics.clusters_total,
        duplicated_files: metrics.duplicated_files,
        threshold: metrics.threshold,
        total_includes: metrics.total_includes.clone(),
        per_kind: metrics.per_kind.clone(),
        diff: metrics.diff.clone(),
        per_file: Vec::new(),
        folders: Vec::new(),
    }
}

/// Builds a compact cluster row: identity, rank, kind, and mass.
///
/// When `path_contains` is active, `first_occurrence` surfaces the first
/// occurrence matching that filter rather than an earlier sibling outside it.
fn cluster_summary(cluster: &ReportCluster, path_contains: Option<&str>) -> ClusterSummary {
    let representative = path_contains
        .filter(|needle| !needle.is_empty())
        .and_then(|needle| {
            cluster
                .occurrences
                .iter()
                .find(|item| item.path.to_string_lossy().contains(needle))
        })
        .or_else(|| cluster.occurrences.first());
    ClusterSummary {
        id: cluster.id.clone(),
        rank: cluster.rank,
        severity: cluster.severity.clone(),
        kind: cluster.kind,
        mass: cluster.mass,
        size_nodes: cluster.canonical_node_count,
        occurrence_count: cluster.occurrence_count,
        language: canonical_language(cluster).to_owned(),
        first_occurrence: representative.map(occurrence_summary),
    }
}

/// Builds one navigation occurrence.
fn occurrence_summary(occurrence: &deslop_core::report::ReportOccurrence) -> OccurrenceSummary {
    OccurrenceSummary {
        path: occurrence.path.to_string_lossy().into_owned(),
        start_byte: occurrence.start_byte,
        end_byte: occurrence.end_byte,
        start_line: occurrence.start_line,
        end_line: occurrence.end_line,
    }
}

//! Compact filterable metadata for hidden clone clusters ([MCP-TOOL-DUPLICATES]).
//!
//! Kept in memory beside a live [`PipelineSession`] so scoped MCP queries
//! (`path_contains`, `languages`, `kinds`, `severities`, `min_size`, `path`,
//! byte range) report how many hidden clusters match *that query* without
//! serialising hidden source paths or content into the canonical `Report` JSON.

use std::path::{Path, PathBuf};

use crate::{
    buckets::{ClusterKind, TotalInclude},
    report::{canonical_language, Report, ReportCluster},
    wire_generated::{DuplicatesFilters, HiddenCountParams},
};

/// One hidden cluster occurrence's path and byte span.
#[derive(Debug, Clone)]
pub struct HiddenOccurrence {
    /// Relative path inside the workspace.
    pub path: PathBuf,
    /// Inclusive start byte offset.
    pub start_byte: usize,
    /// Exclusive end byte offset.
    pub end_byte: usize,
}

/// Filter-relevant facts retained for one hidden clone cluster.
#[derive(Debug, Clone)]
pub struct HiddenClusterMeta {
    /// Folded clone kind.
    pub kind: ClusterKind,
    /// Canonical subtree node count.
    pub canonical_node_count: usize,
    /// Diagnostic severity band.
    pub severity: String,
    /// Canonical language identifier.
    pub language: String,
    /// Paths and spans of the hidden cluster's occurrences.
    pub occurrences: Vec<HiddenOccurrence>,
}

impl HiddenClusterMeta {
    /// Extracts filter-relevant metadata from a hidden [`ReportCluster`].
    #[must_use]
    pub fn from_cluster(cluster: &ReportCluster) -> Self {
        let occurrences = cluster
            .occurrences
            .iter()
            .map(|occ| HiddenOccurrence {
                path: occ.path.clone(),
                start_byte: occ.start_byte,
                end_byte: occ.end_byte,
            })
            .collect();
        Self {
            kind: cluster.kind,
            canonical_node_count: cluster.canonical_node_count,
            severity: cluster.severity.clone(),
            language: canonical_language(cluster).to_owned(),
            occurrences,
        }
    }
}

/// Resolves omitted kinds from the engine's configuration and normalises overrides
/// ([MCP-TOOL-FILTERS-KINDS]). Shared by visible-page filtering and hidden-count
/// filtering so both apply identical rules.
#[must_use]
pub fn effective_duplicate_filters(
    report: &Report,
    requested: &DuplicatesFilters,
) -> DuplicatesFilters {
    let mut filters = requested.clone();
    let kinds = requested
        .kinds
        .clone()
        .unwrap_or_else(|| report.metrics.total_includes.clone());
    filters.kinds = Some(TotalInclude::from_kinds(kinds).kinds().to_vec());
    filters
}

/// Returns `true` when one cluster's filterable fields satisfy `filters`.
#[must_use]
pub fn matches_duplicate_filter_fields(
    filters: &DuplicatesFilters,
    kind: ClusterKind,
    canonical_node_count: usize,
    severity: &str,
    language: &str,
    has_path_fragment: impl Fn(&str) -> bool,
) -> bool {
    filters
        .kinds
        .as_ref()
        .is_none_or(|kinds| kinds.contains(&kind))
        && filters
            .min_size
            .is_none_or(|minimum| canonical_node_count >= minimum)
        && matches_values(filters.severities.as_deref(), |value| value == severity)
        && matches_values(filters.languages.as_deref(), |value| value == language)
        && filters
            .path_contains
            .as_deref()
            .is_none_or(has_path_fragment)
}

/// Compares an occurrence path against a query path, accepting either a full
/// match or a suffix match so workspace-relative queries match absolute paths.
#[must_use]
pub fn occurrence_path_matches(occurrence: &Path, query: &Path) -> bool {
    occurrence == query || occurrence.ends_with(query) || query.ends_with(occurrence)
}

/// Inclusive/exclusive byte-range overlap test.
#[must_use]
pub const fn ranges_overlap(
    left_start: usize,
    left_end: usize,
    right_start: usize,
    right_end: usize,
) -> bool {
    left_start < right_end && right_start < left_end
}

/// Counts hidden clone clusters matching `query`'s filters and optional file or
/// byte-range scope ([MCP-TOOL-DUPLICATES]).
#[must_use]
pub fn count_matching_hidden(
    hidden: &[HiddenClusterMeta],
    report: &Report,
    query: &HiddenCountParams,
) -> usize {
    let filters = effective_duplicate_filters(report, &query.filters);
    hidden
        .iter()
        .filter(|item| matches_scope(item, query))
        .filter(|item| {
            matches_duplicate_filter_fields(
                &filters,
                item.kind,
                item.canonical_node_count,
                &item.severity,
                &item.language,
                |needle| {
                    item.occurrences
                        .iter()
                        .any(|occ| occ.path.to_string_lossy().contains(needle))
                },
            )
        })
        .count()
}

/// Checks whether a hidden cluster touches the optional file or byte-range scope.
fn matches_scope(item: &HiddenClusterMeta, query: &HiddenCountParams) -> bool {
    let Some(path) = query.path.as_deref() else {
        return true;
    };
    let target = Path::new(path);
    match (query.start_byte, query.end_byte) {
        (Some(start), Some(end)) => item.occurrences.iter().any(|occ| {
            occurrence_path_matches(&occ.path, target)
                && ranges_overlap(occ.start_byte, occ.end_byte, start, end)
        }),
        _ => item
            .occurrences
            .iter()
            .any(|occ| occurrence_path_matches(&occ.path, target)),
    }
}

/// Empty language and severity arrays impose no restriction ([MCP-TOOL-FILTERS]).
fn matches_values(values: Option<&[String]>, predicate: impl Fn(&String) -> bool) -> bool {
    values.is_none_or(|items| items.is_empty() || items.iter().any(predicate))
}

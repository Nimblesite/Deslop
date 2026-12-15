//! [MCP-TOOL-FILTERS-KINDS] One effective selection for every cluster-returning tool.

use deslop_core::report::{effective_duplicate_filters, matches_duplicate_filter_fields};

use super::{canonical_language, DuplicatesFilters, Report, ReportCluster};

/// Resolves omitted kinds from the engine's configuration and normalises overrides.
pub(super) fn effective_filters(
    report: &Report,
    requested: &DuplicatesFilters,
) -> DuplicatesFilters {
    effective_duplicate_filters(report, requested)
}

/// Applies every cluster-owned filter before pagination and occurrence budgeting.
pub(super) fn matches_filters(filters: &DuplicatesFilters, cluster: &ReportCluster) -> bool {
    matches_duplicate_filter_fields(
        filters,
        cluster.kind,
        cluster.canonical_node_count,
        &cluster.severity,
        canonical_language(cluster),
        |needle| {
            cluster
                .occurrences
                .iter()
                .any(|item| item.path.to_string_lossy().contains(needle))
        },
    )
}

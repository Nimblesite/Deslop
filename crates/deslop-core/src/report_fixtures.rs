//! Rendered-cluster fixtures for suites that need a report without
//! running the pipeline ([PIPELINE-DETERMINISM], [SEVERITY-MODEL]).
//!
//! A hand-built [`ReportCluster`] literal was copied into a dozen suites
//! across three crates. Every wire field a surface reads has to be
//! answered in each copy, and a copy that omits one renders a zero
//! rather than failing to compile once the field gains a serde default —
//! the silent wrong answer the accuracy contract exists to prevent. One
//! builder instead, so a new wire field is answered once.
//!
//! Compiled only for tests: `deslop-core`'s own `#[cfg(test)]` modules
//! reach it directly, and the other crates enable it through the
//! `test-support` feature they already carry in their dev-dependencies.

use crate::{
    buckets::ClusterKind,
    cluster::ClusterKindJudge,
    fingerprint::Fingerprint,
    report::{CacheStats, Report, ReportCluster, ReportOccurrence},
    report_metrics::RepoMetrics,
};

/// The clone kind every fixture cluster carries unless a suite pins
/// another: the ordinary admitted near-copy ([CLONE-KIND-FOLD]).
pub const FIXTURE_KIND: ClusterKind = ClusterKind::NearlyIdentical;

/// A judge that names every cluster the same kind, for suites that drive
/// the cluster build without a session to measure pairs in.
#[derive(Debug, Clone, Copy)]
pub struct UniformKind(pub ClusterKind);

impl ClusterKindJudge for UniformKind {
    fn kind(&self, _members: &[usize]) -> Option<ClusterKind> {
        Some(self.0)
    }

    fn span_kind(&self, _left: &Fingerprint, _right: &Fingerprint) -> Option<ClusterKind> {
        Some(self.0)
    }
}

/// One visible occurrence over `[start, end)` of `path`, carrying the parser
/// identity the registry assigns that path, with no line
/// information — suites that assert on lines set them explicitly.
#[must_use]
pub fn fixture_occurrence(path: &str, start: usize, end: usize) -> ReportOccurrence {
    ReportOccurrence {
        path: std::path::PathBuf::from(path),
        start_byte: start,
        end_byte: end,
        start_line: 0,
        end_line: 0,
        hidden: false,
        in_diff: None,
        language: crate::pipeline::language_for_path(std::path::Path::new(path)).to_owned(),
    }
}

/// A complete rendered cluster over `occurrences`, of [`FIXTURE_KIND`].
#[must_use]
pub fn fixture_cluster(id: &str, occurrences: Vec<ReportOccurrence>) -> ReportCluster {
    let occurrence_count = occurrences
        .iter()
        .filter(|occurrence| !occurrence.hidden)
        .count();
    let canonical_node_count = 4;
    let mut cluster = ReportCluster {
        id: id.to_owned(),
        rank: 1,
        severity: FIXTURE_KIND.default_diagnostic_severity().to_owned(),
        kind: FIXTURE_KIND,
        mass: crate::cluster::duplicate_mass(FIXTURE_KIND, canonical_node_count, occurrence_count),
        canonical_node_count,
        occurrences_total: occurrences.len(),
        occurrences,
        occurrence_count,
        occurrences_truncated: false,
        intersects_diff: None,
        is_newly_introduced: None,
    };
    restamp_fixture(&mut cluster);
    cluster
}

/// Restamps fixture mass and occurrence counts after membership changes.
pub fn restamp_fixture(cluster: &mut ReportCluster) {
    cluster.occurrences_total = cluster.occurrences.len();
    cluster.occurrence_count = cluster
        .occurrences
        .iter()
        .filter(|occurrence| !occurrence.hidden)
        .count();
    cluster.mass = crate::cluster::duplicate_mass(
        cluster.kind,
        cluster.canonical_node_count,
        cluster.occurrence_count,
    );
}

/// A complete rendered report carrying `clusters` and nothing else —
/// no cache activity, no boilerplate hints, no embedding pass, and the
/// zeroed metrics a corpus with no analysed lines produces.
///
/// Suites that assert on report-level projections ([LIVE-DELTA]) need a
/// `Report` and not just its clusters; hand-building one answers a
/// dozen wire fields that have nothing to do with what is being
/// asserted, and a copy that omits one renders a zero rather than
/// failing to compile.
#[must_use]
pub fn fixture_report(clusters: Vec<ReportCluster>) -> Report {
    Report {
        tool_version: crate::version().to_owned(),
        min_nodes: 4,
        files_analysed: clusters.len(),
        files_skipped: Vec::new(),
        files_misread: Vec::new(),
        clusters_hidden: 0,
        cache_stats: CacheStats::default(),
        metrics: RepoMetrics::default(),
        routing: crate::config::RoutingTuning::default(),
        schema_doc: String::new(),
        boilerplate_hints: Vec::new(),
        embedding_provenance: None,
        clusters,
        clusters_outside_diff: None,
        literal_findings: Vec::new(),
        literal_findings_total: 0,
        literal_findings_hidden: 0,
        literal_findings_capped: false,
        literal_max_findings: 0,
        analysed_buffers: None,
    }
}

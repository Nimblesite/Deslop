//! Terse ASCII text renderer ([CLI-TEXT]).
//!
//! AI-readable pretty-print over the canonical JSON report. No colour,
//! no Unicode box-drawing, line-oriented — consumable by any LLM (not
//! just Claude) as demonstrated in
//! `docs/specs/REPORTING-CONTEXT.md`.

use std::fmt::Write as _;

use crate::{
    report::{Report, ReportCluster},
    report_facts::{included_kind_titles, repo_cluster_count, threshold_verdict, DiffDelta},
    report_location::diff_badge,
};

/// Renders `report` as terse ASCII text suitable for piping to an agent.
#[must_use]
pub fn render_text(report: &Report) -> String {
    let mut out = String::new();
    write_header(&mut out, report);
    write_metrics(&mut out, report);
    write_diff_metrics(&mut out, report);
    write_provenance(&mut out, report);
    write_cache_stats(&mut out, report);
    write_boilerplate_hints(&mut out, report);
    for cluster in &report.clusters {
        write_cluster(&mut out, cluster);
    }
    out
}

/// Writes the one-line repo-wide duplication header and the active
/// threshold verdict per [METRICS-REPO]. The metric is always shown;
/// the threshold line is omitted when no threshold is configured to
/// keep local runs terse.
fn write_metrics(out: &mut String, report: &Report) {
    let metrics = &report.metrics;
    writeln!(
        out,
        "repo: {percent:.1}% duplicated ({dup} / {total} LOC, {clusters} clusters across {files} files)",
        percent = metrics.duplication_percent,
        dup = metrics.duplicated_loc,
        total = metrics.analysed_loc,
        clusters = repo_cluster_count(report),
        files = metrics.duplicated_files,
    ).unwrap_or_default();
    // [METRICS-TOTAL-INCLUDE] The headline counts only the kinds named
    // here, so the total is never mistaken for every relation found.
    // An explicit empty set is named too.
    writeln!(
        out,
        "total counts: {kinds}",
        kinds = included_kind_titles(&metrics.total_includes),
    )
    .unwrap_or_default();
    if let Some(verdict) = threshold_verdict(&metrics.threshold) {
        writeln!(
            out,
            "threshold: {pct:.2}% ({verdict})",
            pct = metrics.threshold.percent,
        )
        .unwrap_or_default();
    }
    // [EXIT-CODES] Per-kind gates print beside the total's, in display
    // order, only when the user set one.
    for row in &metrics.per_kind {
        if let Some(kind_verdict) = threshold_verdict(&row.threshold) {
            writeln!(
                out,
                "{title} threshold: {pct:.2}% ({verdict})",
                title = row.kind.labels().title,
                pct = row.threshold.percent,
                verdict = kind_verdict,
            )
            .unwrap_or_default();
        }
    }
}

/// Writes the diff-scoped metrics block ([METRICS-DIFF-SCOPE]):
/// added-line duplication, the diff gate verdict when one governs, and
/// the newly-introduced delta when `--only-changed` filtered the list.
/// Absent entirely on a run without `--diff`, so no-diff output stays
/// byte-identical.
fn write_diff_metrics(out: &mut String, report: &Report) {
    let Some(diff) = report.metrics.diff.as_ref() else {
        return;
    };
    writeln!(
        out,
        "diff: {percent:.1}% of added lines duplicated ({dup} / {added} added LOC)",
        percent = diff.duplication_percent,
        dup = diff.duplicated_added_loc,
        added = diff.added_loc,
    )
    .unwrap_or_default();
    if let Some(verdict) = threshold_verdict(&diff.threshold) {
        writeln!(
            out,
            "diff threshold: {pct:.2}% ({verdict})",
            pct = diff.threshold.percent,
        )
        .unwrap_or_default();
    }
    write_diff_delta(out, report);
}

/// Writes the `--only-changed` delta line ([CLI-ARG-ONLY-CHANGED],
/// [METRICS-DIFF-SCOPE]): every surviving cluster intersects the diff
/// by construction, split into newly introduced and cross-file with
/// untouched code (#364's requested classification), with the omitted
/// count beside them so all four figures reconcile.
fn write_diff_delta(out: &mut String, report: &Report) {
    let Some(delta) = DiffDelta::of(report) else {
        return;
    };
    writeln!(
        out,
        "delta: {touched} cluster(s) intersect the diff — {newly} newly introduced, {cross_file} cross-file with untouched code; {outside} untouched cluster(s) omitted",
        touched = delta.touched(),
        newly = delta.newly,
        cross_file = delta.cross_file,
        outside = delta.outside,
    ).unwrap_or_default();
}

/// Writes the incremental-cache line so a human running back-to-back
/// analyses can see whether the second run benefited from the cache
/// ([PIPELINE-INCREMENTAL]). Omits the line when both counters are
/// zero — the `--no-incremental` path or the first-ever run.
fn write_cache_stats(out: &mut String, report: &Report) {
    let stats = report.cache_stats;
    if stats.hits == 0 && stats.misses == 0 {
        return;
    }
    writeln!(
        out,
        "cache: {hits} hit / {misses} miss",
        hits = stats.hits,
        misses = stats.misses,
    )
    .unwrap_or_default();
}

/// Writes the one-line summary header.
fn write_header(out: &mut String, report: &Report) {
    writeln!(
        out,
        "deslop {tool} -- {files} file(s), {clusters} cluster(s), {hidden} hidden",
        tool = report.tool_version,
        files = report.files_analysed,
        clusters = report.metrics.clusters_total,
        hidden = report.clusters_hidden,
    )
    .unwrap_or_default();
    for skipped in &report.files_skipped {
        writeln!(out, "skipped {}: {}", skipped.path, skipped.reason).unwrap_or_default();
    }
    if !report.files_misread.is_empty() {
        writeln!(out, "warning: {}", super::MISREAD_FILES_NOTE).unwrap_or_default();
    }
    for path in &report.files_misread {
        writeln!(out, "partly read {path}").unwrap_or_default();
    }
}

/// Writes the embedding provenance line when the pass ran.
fn write_provenance(out: &mut String, report: &Report) {
    let Some(provenance) = report.embedding_provenance.as_ref() else {
        writeln!(out, "embeddings: off").unwrap_or_default();
        return;
    };
    writeln!(
        out,
        "embeddings: {provider}/{model}@{version} ({dims}-d)",
        provider = provenance.provider_id,
        model = provenance.model_id,
        version = provenance.model_version,
        dims = provenance.dimensions,
    )
    .unwrap_or_default();
}

/// Writes import/prologue hygiene hints when report mode is enabled.
fn write_boilerplate_hints(out: &mut String, report: &Report) {
    if report.boilerplate_hints.is_empty() {
        return;
    }
    writeln!(out, "-- boilerplate hints --").unwrap_or_default();
    for hint in &report.boilerplate_hints {
        let count = hint.occurrences.len();
        writeln!(
            out,
            "  [{lang}/{kind}] {rec} ({count} occurrence(s))",
            lang = hint.language,
            kind = hint.kind,
            rec = hint.recommendation,
        )
        .unwrap_or_default();
    }
}

/// Writes one cluster block: rank, id, mass, membership, extent, and
/// the folded clone kind ([CLONE-KIND-FOLD]).
fn write_cluster(out: &mut String, cluster: &ReportCluster) {
    if !cluster.kind.is_clone() {
        writeln!(
            out,
            "[{}] {} matches={} kind={}",
            cluster.id,
            super::INFORMATIONAL_FINDING_NOTE,
            cluster.occurrence_count,
            cluster.kind.wire_label()
        )
        .unwrap_or_default();
        write_cluster_occurrences(out, cluster);
        return;
    }
    writeln!(
        out,
        "#{rank} [{id}] mass={mass} occurrences={occurrences} canonical_nodes={nodes} kind={kind}",
        rank = cluster.rank,
        id = cluster.id,
        mass = cluster.mass,
        occurrences = cluster.occurrence_count,
        nodes = cluster.canonical_node_count,
        kind = cluster.kind.wire_label(),
    )
    .unwrap_or_default();
    write_cluster_occurrences(out, cluster);
}

/// Writes one location row per occurrence, with the diff badge when the
/// run carries one ([OUTPUT-SCHEMA-DIFF-TAGS]) and the hidden label on each
/// occurrence the header does not count ([EXCLUSION-CONFIG]). The location is the
/// wire's line-based span — never a byte range
/// ([LOCATION-LINE-COLUMN]).
fn write_cluster_occurrences(out: &mut String, cluster: &ReportCluster) {
    for occurrence in &cluster.occurrences {
        let badge =
            diff_badge(occurrence.in_diff).map_or_else(String::new, |badge| format!(" {badge}"));
        let hidden = if occurrence.hidden {
            format!(" ({})", super::HIDDEN_OCCURRENCE_NOTE)
        } else {
            String::new()
        };
        writeln!(
            out,
            "  - {path}:{start}:{end}{badge}{hidden}",
            path = occurrence.path.display(),
            start = occurrence.start_line,
            end = occurrence.end_line,
        )
        .unwrap_or_default();
    }
}

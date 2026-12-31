//! Single-file HTML renderer.
//!
//! Human-readable view of the canonical report ([OUTPUT-HUMAN-HTML]).
//! Inline CSS, no JS, no external assets — opens offline. Each cluster
//! is rendered as a Terminal Card per the Kinetic Manuscript design
//! system: one example snippet expanded with syntax highlighting plus
//! a compact list of the other locations. The verbose run metadata
//! (tool version, group counts, embedding provenance, schema doc) is
//! tucked into a single
//! collapsed "Run details" footer so the body of the report stays
//! scannable. CSS lives in [`super::html_css`]; the footer in
//! [`super::html_footer`].

use std::{fmt::Write as _, path::Path};

use crate::{
    render::{
        html_buckets::{facet_css, group_by_first_seen, write_bucket_groups, write_facet_controls},
        html_css::{REPORT_CSS, SITE_CSS},
        html_escape::escape,
        html_footer::write_run_details,
        html_snippets::{render_snippet_body, SnippetLoader},
    },
    report::{canonical_language, Report, ReportCluster, ReportOccurrence},
    report_facts::{included_kind_titles, repo_cluster_count, threshold_verdict, DiffDelta},
    report_location::diff_badge,
    report_metrics::ThresholdSource,
};

/// Renders `report` as a single-file HTML document. `scan_root` is the
/// directory occurrence paths are relative to; pass `None` (e.g. for
/// `--from-report` when the source is no longer available) and snippet
/// bodies degrade to a "source unavailable" placeholder. When
/// `split_by_language` is set the body is divided into one section per
/// language ([OUTPUT-HUMAN-HTML-LANGUAGE-SECTIONS]); otherwise the
/// output is byte-identical to the single ranked list.
#[must_use]
pub fn render_html(report: &Report, scan_root: Option<&Path>, split_by_language: bool) -> String {
    let mut out = String::new();
    write!(
        out,
        "<!doctype html><html lang=\"en\" data-theme=\"dark\"><head>"
    )
    .unwrap_or_default();
    write_head(&mut out, report);
    write!(out, "</head><body><main class=\"report-shell\">").unwrap_or_default();
    write_intro(&mut out, report, split_by_language);
    write_facet_controls(&mut out, &report.clusters);
    let mut snippets = SnippetLoader::new(scan_root);
    write_clusters(&mut out, report, &mut snippets, split_by_language);
    write_run_details(&mut out, report, escape);
    write!(out, "</main></body></html>").unwrap_or_default();
    out
}

/// Writes `<head>` metadata and the inline stylesheet.
fn write_head(out: &mut String, report: &Report) {
    write!(out, "<meta charset=\"utf-8\">").unwrap_or_default();
    write!(
        out,
        "<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">",
    )
    .unwrap_or_default();
    write!(
        out,
        "<title>Deslop report — {clusters} duplicate group(s) across {files} file(s)</title>",
        clusters = report.metrics.clusters_total,
        files = report.files_analysed,
    )
    .unwrap_or_default();
    write!(
        out,
        "<style>{SITE_CSS}{REPORT_CSS}{facets}</style>",
        facets = facet_css(&report.clusters),
    )
    .unwrap_or_default();
}

/// Writes the page title and a one-paragraph plain-English summary
/// telling the reader what the report is and how to read it. When
/// `split_by_language` is set the lede gains a per-language breakdown
/// ([OUTPUT-HUMAN-HTML-LANGUAGE-SECTIONS]); otherwise it is unchanged.
fn write_intro(out: &mut String, report: &Report, split_by_language: bool) {
    let mut lede = intro_summary(report);
    if split_by_language {
        let breakdown = language_breakdown(report);
        if !breakdown.is_empty() {
            lede.push(' ');
            lede.push_str(&breakdown);
        }
    }
    write!(
        out,
        "<h1>Deslop report</h1><p class=\"lede\">{summary}</p>",
        summary = escape(&lede),
    )
    .unwrap_or_default();
    write_metrics_banner(out, report);
}

/// Writes the repo-wide duplication banner per [METRICS-REPO]. Colour
/// comes from a class selector driven by the **governing** threshold
/// verdict so themes override it cleanly:
/// `metrics-banner--ok` (green) / `--breached` (red) / `--neutral`.
fn write_metrics_banner(out: &mut String, report: &Report) {
    let governing = governing_threshold(report);
    let variant = match (governing.source, governing.breached) {
        (ThresholdSource::None, _) => "neutral",
        (_, true) => "breached",
        (_, false) => "ok",
    };
    write!(
        out,
        "<p class=\"metrics-banner metrics-banner--{variant}\">{body}</p>",
        body = escape(&metrics_banner_text(report)),
    )
    .unwrap_or_default();
}

/// The gate that governs the banner colour and the run's exit code:
/// the diff-scoped threshold when the CLI resolved one onto the diff
/// (`--only-changed`), otherwise the repo-wide threshold
/// ([METRICS-DIFF-SCOPE]). The page must never render green while the
/// run exited breached.
fn governing_threshold(report: &Report) -> &crate::report_metrics::ThresholdSummary {
    // [EXIT-CODES-KINDS] A breached kind governs even when the total passes.
    if let Some(row) = report
        .metrics
        .per_kind
        .iter()
        .find(|row| row.threshold.breached)
    {
        return &row.threshold;
    }
    match report.metrics.diff.as_ref() {
        Some(diff) if !matches!(diff.threshold.source, ThresholdSource::None) => &diff.threshold,
        _ if matches!(report.metrics.threshold.source, ThresholdSource::None) => report
            .metrics
            .per_kind
            .iter()
            .find(|row| !matches!(row.threshold.source, ThresholdSource::None))
            .map_or(&report.metrics.threshold, |row| &row.threshold),
        _ => &report.metrics.threshold,
    }
}

/// Plain-English metrics + threshold sentence rendered inside the
/// banner. Kept as text (not HTML) so escaping is uniform with the
/// rest of the intro.
fn metrics_banner_text(report: &Report) -> String {
    let metrics = &report.metrics;
    let head = format!(
        "repo: {pct:.1}% duplicated ({dup} / {total} LOC, {clusters} clusters across {files} files)",
        pct = metrics.duplication_percent,
        dup = metrics.duplicated_loc,
        total = metrics.analysed_loc,
        clusters = repo_cluster_count(report),
        files = metrics.duplicated_files,
    );
    let mut sentence = match threshold_verdict(&metrics.threshold) {
        None => head,
        Some(verdict) => format!(
            "{head} · threshold {pct:.2}% ({verdict})",
            pct = metrics.threshold.percent
        ),
    };
    // [METRICS-TOTAL-INCLUDE] The banner names what the total counts,
    // so a reader who sees Similar findings below is not surprised the
    // headline ignores them. An explicit empty set is named too.
    write!(
        sentence,
        " · total counts: {kinds}",
        kinds = included_kind_titles(&metrics.total_includes),
    )
    .unwrap_or_default();
    // [EXIT-CODES] Per-kind gate verdicts, display order, only the
    // kinds the user gated.
    for row in &metrics.per_kind {
        if let Some(verdict) = threshold_verdict(&row.threshold) {
            write!(
                sentence,
                " · {title} threshold {pct:.2}% ({verdict})",
                title = row.kind.labels().title,
                pct = row.threshold.percent,
            )
            .unwrap_or_default();
        }
    }
    sentence.push_str(&diff_banner_text(report));
    sentence
}

/// Diff-scoped tail of the metrics banner ([METRICS-DIFF-SCOPE]):
/// added-line duplication, the governing diff-gate verdict when the
/// CLI resolved one, and under `--only-changed` the four-figure delta.
/// Empty on a no-diff run so the banner stays byte-identical.
fn diff_banner_text(report: &Report) -> String {
    let Some(diff) = report.metrics.diff.as_ref() else {
        return String::new();
    };
    let mut tail = format!(
        " · diff: {pct:.1}% of added lines duplicated ({dup} / {added} added LOC)",
        pct = diff.duplication_percent,
        dup = diff.duplicated_added_loc,
        added = diff.added_loc,
    );
    if let Some(verdict) = threshold_verdict(&diff.threshold) {
        write!(
            tail,
            " · diff threshold {pct:.2}% ({verdict})",
            pct = diff.threshold.percent,
        )
        .unwrap_or_default();
    }
    tail.push_str(&diff_delta_segment(report));
    tail
}

/// The `--only-changed` delta segment: newly introduced, cross-file
/// with untouched code (#364's requested classification), and the
/// omitted count. Empty unless the filter ran.
fn diff_delta_segment(report: &Report) -> String {
    let Some(delta) = DiffDelta::of(report) else {
        return String::new();
    };
    format!(
        " · {newly} newly introduced group(s), {cross_file} cross-file with untouched code, {outside} untouched group(s) omitted",
        newly = delta.newly,
        cross_file = delta.cross_file,
        outside = delta.outside,
    )
}

/// Builds the plain-English intro line. Avoids jargon; says what was
/// found, where to focus, and how the page is organised.
fn intro_summary(report: &Report) -> String {
    let groups = report.metrics.clusters_total;
    let files = report.files_analysed;
    let hidden = report.clusters_hidden;
    if report.clusters.is_empty() {
        return format!("Scanned {files} file(s). No duplicated code worth reporting was found.");
    }
    let mut sentence =
        format!("Scanned {files} file(s) and found {groups} group(s) of duplicated code. ");
    sentence.push_str(
        "Clones are ranked by duplicated mass. Shape-only findings are informational and listed last.",
    );
    if hidden > 0 {
        write!(sentence, " ({hidden} group(s) were hidden by your config.)").unwrap_or_default();
    }
    sentence
}

/// Dispatches between the single ranked list and the per-language
/// sections ([OUTPUT-HUMAN-HTML-LANGUAGE-SECTIONS]). The flat path is
/// used for an empty report so the "no duplication" message is
/// identical in both modes.
fn write_clusters(
    out: &mut String,
    report: &Report,
    snippets: &mut SnippetLoader<'_>,
    split_by_language: bool,
) {
    if split_by_language && !report.clusters.is_empty() {
        write_clusters_by_language(out, report, snippets);
    } else {
        write_clusters_flat(out, report, snippets);
    }
}

/// Writes the single "Duplicate groups" section, its cards grouped into
/// per-bucket expanders ([FACET-HTML]) in global worst-first order.
fn write_clusters_flat(out: &mut String, report: &Report, snippets: &mut SnippetLoader<'_>) {
    write!(out, "<section><h2>Findings</h2>").unwrap_or_default();
    if report.clusters.is_empty() {
        write!(out, "<p class=\"empty\">No duplication detected.</p>").unwrap_or_default();
    }
    write_bucket_groups(
        out,
        &report.clusters,
        snippets,
        &report.metrics.total_includes,
    );
    write!(out, "</section>").unwrap_or_default();
}

/// Writes one `<section>` per language, each headed by the language
/// display name and its group count, its cards grouped into per-bucket
/// expanders ([FACET-HTML]). Sections are ordered by worst cluster
/// weight (first-seen in the globally worst-first list) and clusters
/// keep their worst-first order within each section.
fn write_clusters_by_language(out: &mut String, report: &Report, snippets: &mut SnippetLoader<'_>) {
    for (language, clusters) in group_clusters_by_language(&report.clusters) {
        write!(
            out,
            "<section><h2>{name} — {count} group(s)</h2>",
            name = escape(language_display_name(language)),
            count = clusters.len(),
        )
        .unwrap_or_default();
        write_bucket_groups(out, clusters, snippets, &report.metrics.total_includes);
        write!(out, "</section>").unwrap_or_default();
    }
}

/// Buckets clusters by their canonical occurrence's language, preserving
/// the input worst-first order within each bucket. Delegates to the
/// shared first-seen grouper so language sections and bucket groups
/// order identically.
fn group_clusters_by_language(clusters: &[ReportCluster]) -> Vec<(&str, Vec<&ReportCluster>)> {
    group_by_first_seen(clusters, canonical_language)
}

/// One-line per-language count clause for the intro lede, worst-first.
fn language_breakdown(report: &Report) -> String {
    let groups = group_clusters_by_language(&report.clusters);
    if groups.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = groups
        .iter()
        .map(|(language, clusters)| {
            format!("{} ({})", language_display_name(language), clusters.len())
        })
        .collect();
    format!("By language: {}.", parts.join(" · "))
}

/// Human display name for a language id used in section headings.
fn language_display_name(language: &str) -> &'static str {
    match language {
        "osprey" | "osprey-ml" | "osprey-python" => "Osprey",
        "csharp" => "C#",
        "rust" => "Rust",
        "python" => "Python",
        "dart" => "Dart",
        "javascript" => "JavaScript",
        "typescript" => "TypeScript",
        "tsx" => "TSX",
        "fsharp" => "F#",
        "php" => "PHP",
        "go" => "Go",
        "c" => "C",
        "cpp" => "C++",
        "bash" => "Bash",
        "java" => "Java",
        _ => "Other",
    }
}

/// Writes a neutral mass-only duplicate card.
pub(super) fn write_cluster_card(
    out: &mut String,
    cluster: &ReportCluster,
    snippets: &mut SnippetLoader<'_>,
) {
    let occurrences = &cluster.occurrences;
    let labels = cluster.kind.labels();
    write!(
        out,
        "<article class=\"cluster-card cluster-card--{kind}{diff_class}\">\
         <header class=\"cluster-card__head\">\
         <h3 class=\"cluster-card__title\" title=\"{taxonomy}\">{title}</h3>\
         <span class=\"cluster-card__cost\">{cost}</span>\
         </header>",
        kind = labels.css_suffix,
        taxonomy = escape(labels.taxonomy),
        title = escape(labels.title),
        diff_class = diff_card_class(cluster),
        cost = escape(&cost_chip(cluster)),
    )
    .unwrap_or_default();
    write_example(out, occurrences, snippets);
    write_also_list(out, occurrences, snippets);
    write!(out, "</article>").unwrap_or_default();
}

/// Card class suffix for a cluster the verified diff touches
/// ([OUTPUT-SCHEMA-DIFF-TAGS]): `" in-diff"` when any non-hidden
/// occurrence carries added lines, empty otherwise — including on
/// no-diff runs, so their markup stays byte-identical.
fn diff_card_class(cluster: &ReportCluster) -> &'static str {
    match cluster.intersects_diff {
        Some(true) => " in-diff",
        Some(false) | None => "",
    }
}

/// Badge markup for an occurrence's diff membership, sourced from the
/// shared [`diff_badge`] helper. Empty on a no-diff run.
fn diff_badge_markup(in_diff: Option<bool>) -> String {
    diff_badge(in_diff).map_or_else(String::new, |badge| {
        format!(
            " <span class=\"diff-badge\">{badge}</span>",
            badge = escape(badge),
        )
    })
}

/// Returns the exact cluster mass and canonical extent.
fn cost_chip(cluster: &ReportCluster) -> String {
    if !cluster.kind.is_clone() {
        return format!(
            "{} {} matches",
            super::INFORMATIONAL_FINDING_NOTE,
            cluster.occurrence_count
        );
    }
    format!(
        "mass {} · {} canonical nodes · {} occurrences",
        cluster.mass, cluster.canonical_node_count, cluster.occurrence_count
    )
}

/// Renders the canonical example: file path label + highlighted
/// snippet body.
fn write_example(
    out: &mut String,
    occurrences: &[ReportOccurrence],
    snippets: &mut SnippetLoader<'_>,
) {
    let Some(example) = occurrences.first() else {
        return;
    };
    let language = example.language.as_str();
    let location = snippets.location(&example.path, example.start_byte);
    let badge = diff_badge_markup(example.in_diff);
    match snippets.snippet(&example.path, example.start_byte, example.end_byte) {
        Some((source, start_line)) => {
            write!(
                out,
                "<p class=\"cluster-card__example\">Example — {location}{badge}</p>",
                location = escape(&location),
            )
            .unwrap_or_default();
            out.push_str(&render_snippet_body(source, start_line, language));
        }
        None => {
            write!(
                out,
                "<p class=\"cluster-card__example\">Example — {location}{badge}</p>\
                 <p class=\"snippet-missing\">Source unavailable on disk.</p>",
                location = escape(&location),
            )
            .unwrap_or_default();
        }
    }
}

/// Renders the compact "also found in …" tail.
fn write_also_list(
    out: &mut String,
    occurrences: &[ReportOccurrence],
    snippets: &mut SnippetLoader<'_>,
) {
    if occurrences.len() <= 1 {
        return;
    }
    let inline_cap = 6_usize;
    let inline_end = occurrences.len().min(inline_cap);
    write!(
        out,
        "<p class=\"cluster-card__example\">Also found in:</p><ul class=\"also-list\">"
    )
    .unwrap_or_default();
    for occ in occurrences.iter().take(inline_end).skip(1) {
        write_also_item(out, occ, snippets);
    }
    write!(out, "</ul>").unwrap_or_default();
    if occurrences.len() > inline_cap {
        let extra = occurrences.len().saturating_sub(inline_cap);
        write!(
            out,
            "<details class=\"also-toggle\"><summary>Show {extra} more location(s)</summary><ul class=\"also-list\">",
        ).unwrap_or_default();
        for occ in occurrences.iter().skip(inline_cap) {
            write_also_item(out, occ, snippets);
        }
        write!(out, "</ul></details>").unwrap_or_default();
    }
}

/// One row in the "also found in" list.
fn write_also_item(out: &mut String, occ: &ReportOccurrence, snippets: &mut SnippetLoader<'_>) {
    let class = if occ.hidden { "is-hidden" } else { "" };
    let suffix = if occ.hidden {
        format!(" · {}", super::HIDDEN_OCCURRENCE_NOTE)
    } else {
        String::new()
    };
    let location = snippets.location(&occ.path, occ.start_byte);
    write!(
        out,
        "<li class=\"{class}\">{location}{badge}<span class=\"also-loc\">{suffix}</span></li>",
        location = escape(&location),
        badge = diff_badge_markup(occ.in_diff),
    )
    .unwrap_or_default();
}

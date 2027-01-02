//! Mass-only CLI summary rendering.

use deslop_core::{
    render::{HIDDEN_OCCURRENCE_NOTE, INFORMATIONAL_FINDING_NOTE, MISREAD_FILES_NOTE},
    report::{ReportCluster, ReportOccurrence},
    report_facts::DiffDelta,
    Report,
};

use super::{theme::Theme, ColorChoice};

/// Number of clusters shown in the stderr summary.
const TOP_CLUSTERS_IN_SUMMARY: usize = 10;
/// Skipped or partly read files listed on stderr; the report lists them all.
const FILES_IN_SUMMARY: usize = 10;
/// Maximum distinct file names listed inline in a cluster row.
const MAX_FILE_COUNT_SUMMARY_SEGMENTS: usize = 3;
/// Matches VSIX display slugs and the MCP cluster-id prefix floor.
const CLUSTER_SLUG_LENGTH: usize = 7;

/// Prints the summary block to stderr.
pub fn summary(color: ColorChoice, report: &Report, technical: bool) {
    let theme = Theme::pick(color);
    eprintln!();
    write_headline(&theme, report);
    write_diff_delta_line(&theme, report);
    write_hidden_line(&theme, report);
    write_skipped_lines(&theme, report);
    write_misread_lines(&theme, report);
    write_cache_line(&theme, report, technical);
    write_provenance_line(&theme, report, technical);
    if report.clusters.is_empty() {
        write_clean_line(&theme, report);
        return;
    }
    write_severity_line(&theme, report);
    write_worst_offender_line(&theme, report);
    eprintln!();
    write_top_clusters_header(&theme, report, technical);
    for cluster in report.clusters.iter().take(TOP_CLUSTERS_IN_SUMMARY) {
        render_cluster(&theme, cluster, technical);
    }
    write_omitted_clusters(&theme, report);
    write_next_steps(&theme);
}

/// Top line with cluster count and total engine-authored mass.
fn write_headline(theme: &Theme, report: &Report) {
    eprintln!(
        "{bold}Found {clusters} groups of duplicated code{reset} across {files} file(s)",
        bold = theme.bold,
        reset = theme.reset,
        clusters = report.metrics.clusters_total,
        files = report.files_analysed,
    );
}

/// Diff-scoped cluster delta line.
fn write_diff_delta_line(theme: &Theme, report: &Report) {
    let Some(delta) = DiffDelta::of(report) else {
        return;
    };
    eprintln!(
        "  {bold}{newly} group(s) newly introduced by this diff, {cross_file} cross-file with untouched code{reset} {dim}({outside} untouched group(s) omitted by --only-changed){reset}",
        bold = theme.bold,
        dim = theme.dim,
        reset = theme.reset,
        newly = delta.newly,
        cross_file = delta.cross_file,
        outside = delta.outside,
    );
}

/// Reports clusters removed from the visible report by engine policy.
fn write_hidden_line(theme: &Theme, report: &Report) {
    if report.clusters_hidden == 0 {
        return;
    }
    eprintln!(
        "  {dim}({hidden} more groups hidden by built-in noise filters or report policy){reset}",
        dim = theme.dim,
        reset = theme.reset,
        hidden = report.clusters_hidden,
    );
}

/// [LANG-CAND-OSPREY-UNPARSED] Names what the numbers above leave out.
fn write_skipped_lines(theme: &Theme, report: &Report) {
    let count = report.files_skipped.len();
    if count == 0 {
        return;
    }
    let noun = if count == 1 { "file" } else { "files" };
    eprintln!(
        "  {bold}{count} {noun} skipped{reset} (could not be analysed):",
        bold = theme.bold,
        reset = theme.reset,
    );
    write_file_lines(
        report
            .files_skipped
            .iter()
            .map(|skipped| format!("{}: {}", skipped.path, skipped.reason)),
    );
}

/// [LANG-CAND-CPP-MISREAD] Warns that the findings may miss duplicates in
/// files the grammar could not fully read, and names them.
fn write_misread_lines(theme: &Theme, report: &Report) {
    let count = report.files_misread.len();
    if count == 0 {
        return;
    }
    let noun = if count == 1 { "file" } else { "files" };
    eprintln!(
        "  {bold}warning: {count} {noun} only partly read{reset}. {MISREAD_FILES_NOTE}",
        bold = theme.bold,
        reset = theme.reset,
    );
    write_file_lines(report.files_misread.iter().cloned());
}

/// Lists the first few files of a longer list the report carries whole.
fn write_file_lines(files: impl ExactSizeIterator<Item = String>) {
    let unlisted = files.len().saturating_sub(FILES_IN_SUMMARY);
    for file in files.take(FILES_IN_SUMMARY) {
        eprintln!("    {file}");
    }
    if unlisted > 0 {
        eprintln!("    ...and {unlisted} more in the report");
    }
}

/// Empty-body closer.
fn write_clean_line(theme: &Theme, report: &Report) {
    let omitted = report.clusters_outside_diff.unwrap_or(0);
    if omitted > 0 {
        eprintln!(
            "  {green}✔ no diff-affected duplication — {omitted} untouched group(s) omitted by --only-changed.{reset}",
            green = theme.green,
            reset = theme.reset,
        );
    } else {
        eprintln!(
            "  {green}✔ no duplication detected — your codebase is clean.{reset}",
            green = theme.green,
            reset = theme.reset,
        );
    }
}

/// Cache-stats line.
fn write_cache_line(theme: &Theme, report: &Report, technical: bool) {
    let cache = report.cache_stats;
    if cache.hits == 0 && cache.misses == 0 {
        return;
    }
    if technical {
        eprintln!(
            "  {dim}cache: {hits} hit / {misses} miss{reset}",
            dim = theme.dim,
            reset = theme.reset,
            hits = cache.hits,
            misses = cache.misses,
        );
    } else if cache.hits > 0 {
        eprintln!(
            "  {dim}skipped {hits} unchanged file(s) using the cache{reset}",
            dim = theme.dim,
            reset = theme.reset,
            hits = cache.hits,
        );
    }
}

/// Embedding provenance without leaking pair measurements onto clusters.
fn write_provenance_line(theme: &Theme, report: &Report, technical: bool) {
    let Some(provenance) = report.embedding_provenance.as_ref() else {
        return;
    };
    if technical {
        eprintln!(
            "  {dim}pair admission embeddings: {provider}/{model}@{version} ({dims}-d, indexed {indexed}/{attempted}, failures {failed}){reset}",
            dim = theme.dim,
            reset = theme.reset,
            provider = provenance.provider_id,
            model = provenance.model_id,
            version = provenance.model_version,
            dims = provenance.dimensions,
            indexed = provenance.indexed_subtrees,
            failed = provenance.failed_subtrees,
            attempted = provenance.attempted_subtrees,
        );
    } else {
        eprintln!(
            "  {dim}meaning-based pair admission enabled{reset}",
            dim = theme.dim,
            reset = theme.reset,
        );
    }
}

/// Counts diagnostic levels independently of duplication weight.
fn write_severity_line(theme: &Theme, report: &Report) {
    let levels = ["error", "warning", "information", "hint", "none"];
    let parts: Vec<String> = levels
        .iter()
        .filter_map(|level| {
            let count = report
                .clusters
                .iter()
                .filter(|cluster| cluster.severity == *level)
                .count();
            (count > 0).then(|| format!("{count} × {level}"))
        })
        .collect();
    eprintln!(
        "  {dim}diagnostic severity: {parts}{reset}",
        dim = theme.dim,
        reset = theme.reset,
        parts = parts.join(" · "),
    );
}

/// Names the highest-mass cluster.
fn write_worst_offender_line(theme: &Theme, report: &Report) {
    let Some(worst) = report
        .clusters
        .iter()
        .find(|cluster| cluster.kind.is_clone())
    else {
        return;
    };
    eprintln!(
        "  {bold}Highest mass:{reset} {mass} from {occurrences} occurrences × {nodes} canonical nodes in {cyan}{files}{reset}",
        bold = theme.bold,
        cyan = theme.cyan,
        reset = theme.reset,
        mass = worst.mass,
        occurrences = worst.occurrence_count,
        nodes = worst.canonical_node_count,
        files = summarise_files(&worst.occurrences),
    );
}

/// Heading for the mass-ranked list.
fn write_top_clusters_header(theme: &Theme, report: &Report, technical: bool) {
    eprintln!(
        "{bold}Top {count} findings{reset}",
        bold = theme.bold,
        reset = theme.reset,
        count = report.clusters.len().min(TOP_CLUSTERS_IN_SUMMARY),
    );
    if technical {
        eprintln!(
            "  {dim}columns: id, kind, rank, mass, occurrences, canonical AST nodes, files{reset}",
            dim = theme.dim,
            reset = theme.reset,
        );
    }
}

/// [UX-CLUSTER-IDENTITY] Stable identity leads every row; rank is only ordering.
fn render_cluster(theme: &Theme, cluster: &ReportCluster, technical: bool) {
    let facts = cluster_facts(cluster, technical);
    eprintln!(
        "  {bold}{id}{reset} {title} — {facts} in {cyan}{files}{reset}",
        bold = theme.bold,
        reset = theme.reset,
        cyan = theme.cyan,
        id = short_id(&cluster.id),
        title = cluster.kind.labels().title,
        files = summarise_files(&cluster.occurrences),
    );
}

/// Informational rows have no rank; technical clone rows add canonical AST size.
fn cluster_facts(cluster: &ReportCluster, technical: bool) -> String {
    if !cluster.kind.is_clone() {
        return format!(
            "{INFORMATIONAL_FINDING_NOTE} {} matches",
            cluster.occurrence_count
        );
    }
    let facts = format!(
        "rank #{}, mass {}, {} occurrences",
        cluster.rank, cluster.mass, cluster.occurrence_count
    );
    if technical {
        format!("{facts}, {} AST nodes", cluster.canonical_node_count)
    } else {
        facts
    }
}

/// Stable short id for display.
fn short_id(id: &str) -> &str {
    id.get(..CLUSTER_SLUG_LENGTH).unwrap_or(id)
}

/// Reports rows omitted from the terminal summary.
fn write_omitted_clusters(theme: &Theme, report: &Report) {
    if report.clusters.len() <= TOP_CLUSTERS_IN_SUMMARY {
        return;
    }
    eprintln!(
        "  {dim}... {more} more in the full report{reset}",
        dim = theme.dim,
        reset = theme.reset,
        more = report
            .clusters
            .len()
            .saturating_sub(TOP_CLUSTERS_IN_SUMMARY),
    );
}

/// Closing advice.
fn write_next_steps(theme: &Theme) {
    eprintln!();
    eprintln!(
        "{bold}Next:{reset} open the .html report to inspect occurrences or explicitly compare two endpoints.",
        bold = theme.bold,
        reset = theme.reset,
    );
}

/// [EXCLUSION-CONFIG] Names the files behind the occurrence count beside it.
/// That count leaves out occurrences `report_hide` matched, so they are
/// reported separately instead of being listed as if they were counted.
fn summarise_files(occurrences: &[ReportOccurrence]) -> String {
    let (hidden, counted): (Vec<_>, Vec<_>) =
        occurrences.iter().partition(|occurrence| occurrence.hidden);
    let files = name_files(&counted);
    if hidden.is_empty() {
        return files;
    }
    format!("{files} (+{} {HIDDEN_OCCURRENCE_NOTE})", hidden.len())
}

/// Collapses occurrences into their distinct file names, up to the inline cap.
fn name_files(occurrences: &[&ReportOccurrence]) -> String {
    let mut names: Vec<String> = Vec::new();
    for occurrence in occurrences {
        let name = occurrence
            .path
            .file_name()
            .map_or_default(|value| value.to_string_lossy().into_owned());
        if !names.contains(&name) {
            names.push(name);
        }
        if names.len() >= MAX_FILE_COUNT_SUMMARY_SEGMENTS {
            break;
        }
    }
    append_unshown_file_count(&names, occurrences)
}

/// Appends the number of additional files beyond the inline cap.
fn append_unshown_file_count(names: &[String], occurrences: &[&ReportOccurrence]) -> String {
    let shown = names.join(", ");
    let unique_count = occurrences
        .iter()
        .map(|occurrence| occurrence.path.as_path())
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    if unique_count <= names.len() {
        return shown;
    }
    format!(
        "{shown} (+{} more)",
        unique_count.saturating_sub(names.len())
    )
}

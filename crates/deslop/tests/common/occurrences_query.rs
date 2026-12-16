//! Occurrence- and metric-level queries over a rendered JSON report:
//! paths, texts, byte extents and visible duplicated lines.

use super::*;

/// Every visible cluster as `id mass=N [files]`, in report order — the
/// whole published surface as one comparable list. Two suites pinning
/// that an operator change (or a rename with no anchor) publishes
/// nothing carried byte-identical copies of this rendering.
pub(crate) fn published_with_mass(report: &Value) -> Vec<String> {
    clusters(report)
        .iter()
        .map(|cluster| {
            format!(
                "{id} mass={mass} {files:?}",
                id = cluster_id(cluster),
                mass = field(cluster, "mass").as_u64().unwrap_or(0),
                files = occurrence_files(cluster),
            )
        })
        .collect()
}

/// Every visible cluster as `(rank, id, mass)`, sorted — the ranking a
/// report commits to ([RANK-MASS-SUM]), in a form two suites compare
/// against an expected order.
pub(crate) fn rankable(report: &Value) -> Vec<(u64, &str, u64)> {
    let mut rows: Vec<(u64, &str, u64)> = clusters(report)
        .iter()
        .map(|cluster| {
            (
                field(cluster, "rank").as_u64().unwrap_or(0),
                cluster_id(cluster),
                field(cluster, "mass").as_u64().unwrap_or(0),
            )
        })
        .collect();
    rows.sort_unstable();
    rows
}

/// The occurrence texts of every cluster that quotes `needle`, so a suite
/// can assert on what the report actually published for a marker rather
/// than on cluster identity.
///
/// # Errors
///
/// Returns an error when an occurrence's source slice cannot be read.
pub(crate) fn clusters_touching(
    report: &Value,
    scan_root: &Path,
    needle: &str,
) -> Result<Vec<Vec<String>>> {
    let mut hits = Vec::new();
    for cluster in clusters(report) {
        let texts = occurrence_texts(scan_root, cluster)?;
        if texts.iter().any(|text| text.contains(needle)) {
            hits.push(texts);
        }
    }
    Ok(hits)
}

/// The first visible cluster whose occurrences reach every path in
/// `sides`, or an error carrying `missing` — the shape both rename pins
/// look for, where absence is the false negative they exist to catch.
///
/// # Errors
///
/// Returns an error spelled `missing` when no visible cluster spans them.
pub(crate) fn cluster_spanning_sides<'a>(
    report: &'a Value,
    sides: &[&str],
    missing: &str,
) -> Result<&'a Value> {
    clusters(report)
        .iter()
        .find(|cluster| {
            sides.iter().all(|side| {
                occurrences(cluster).iter().any(|occurrence| {
                    field(occurrence, "path")
                        .as_str()
                        .unwrap_or_default()
                        .ends_with(side)
                })
            })
        })
        .ok_or_else(|| anyhow!("{missing}"))
}

/// The report's `clusters_hidden` count (suppressed-cluster telemetry), or
/// `0` when absent.
pub(crate) fn clusters_hidden(report: &Value) -> u64 {
    field(report, "clusters_hidden").as_u64().unwrap_or(0)
}

/// The relative path of a single occurrence, erroring when absent.
pub(crate) fn occurrence_path(occurrence: &Value) -> Result<&str> {
    field(occurrence, "path")
        .as_str()
        .ok_or_else(|| anyhow!("reported occurrence is missing path"))
}

/// True when an occurrence is rendered but marked hidden — present in a
/// cluster's `size`, absent from the report a human reads and from every
/// line metric. A count alone cannot see the difference, so assertions
/// that care about *shown* occurrences ask this instead.
pub(crate) fn occurrence_is_hidden(occurrence: &Value) -> bool {
    field(occurrence, "hidden").as_bool().unwrap_or(false)
}

/// The relative paths of every occurrence in `cluster`, in report order.
pub(crate) fn occurrence_paths(cluster: &Value) -> Vec<String> {
    occurrences(cluster)
        .iter()
        .filter_map(|occurrence| field(occurrence, "path").as_str().map(ToOwned::to_owned))
        .collect()
}

/// The bare file names (no directory) of every occurrence in `cluster`.
pub(crate) fn occurrence_files(cluster: &Value) -> Vec<String> {
    occurrences(cluster)
        .iter()
        .filter_map(|occurrence| {
            field(occurrence, "path")
                .as_str()
                .and_then(|path| Path::new(path).file_name())
                .map(|name| name.to_string_lossy().into_owned())
        })
        .collect()
}

/// The reported paths of every occurrence in `cluster`, as a set. The one
/// spelling of "which files does this finding name?" for suites that
/// compare a cluster's membership against an expected set.
pub(crate) fn occurrence_path_set(cluster: &Value) -> BTreeSet<&str> {
    occurrences(cluster)
        .iter()
        .filter_map(|occurrence| field(occurrence, "path").as_str())
        .collect()
}

/// Every occurrence in `cluster` reported in a file whose path ends with
/// `file`, in report order. Suffix matching, so a suite names the bare
/// file wherever the fixture nests it.
pub(crate) fn occurrences_in<'a>(cluster: &'a Value, file: &str) -> Vec<&'a Value> {
    occurrences(cluster)
        .iter()
        .filter(|occurrence| {
            field(occurrence, "path")
                .as_str()
                .is_some_and(|path| path.ends_with(file))
        })
        .collect()
}

/// Whether `cluster` shows an occurrence in the file ending with `file` that
/// spans exactly `lines`: the shape of "this side kept its full extent".
pub(crate) fn has_occurrence_spanning(cluster: &Value, file: &str, lines: (u64, u64)) -> bool {
    occurrences_in(cluster, file)
        .iter()
        .any(|occurrence| occurrence_line_span(occurrence) == lines)
}

/// True when any *visible* occurrence path in `report` has `name` as a
/// path component. Split on both separators so this holds on Windows
/// runners too; a leak into an excluded directory is named by that
/// directory wherever it sits under the scan root.
pub(crate) fn report_has_path_component(report: &Value, name: &str) -> bool {
    clusters(report).iter().any(|cluster| {
        occurrence_paths(cluster)
            .iter()
            .any(|path| path.split(['/', '\\']).any(|part| part == name))
    })
}

/// The source slice each occurrence in `cluster` points at, in report order.
pub(crate) fn occurrence_texts(scan_root: &Path, cluster: &Value) -> Result<Vec<String>> {
    occurrences(cluster)
        .iter()
        .map(|occurrence| occurrence_text(scan_root, occurrence))
        .collect()
}

/// Reads the source slice an occurrence points at, resolving its `path`
/// relative to `scan_root` and slicing `[start_byte, end_byte)`.
pub(crate) fn occurrence_text(scan_root: &Path, occurrence: &Value) -> Result<String> {
    let path = occurrence_path(occurrence)?;
    let source = fs::read_to_string(scan_root.join(path))?;
    let start = occurrence_byte(occurrence, "start_byte")?;
    let end = occurrence_byte(occurrence, "end_byte")?;
    source
        .get(start..end)
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow!("reported occurrence range is invalid"))
}

/// Reads a `usize` byte-offset field (`start_byte` / `end_byte`) off an
/// occurrence.
pub(crate) fn occurrence_byte(occurrence: &Value, field: &str) -> Result<usize> {
    occurrence
        .get(field)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| anyhow!("reported occurrence is missing {field}"))
}

/// Collapses every reported occurrence whose source text satisfies
/// `predicate` into a one-line summary. Tests assert the returned list is
/// empty to prove a benign pattern was not surfaced as a duplicate.
pub(crate) fn summaries_where(
    report: &Value,
    scan_root: &Path,
    predicate: impl Fn(&str) -> bool,
) -> Result<Vec<String>> {
    let mut summaries = Vec::new();
    for cluster in clusters(report) {
        for occurrence in occurrences(cluster) {
            let text = occurrence_text(scan_root, occurrence)?;
            if predicate(&text) {
                summaries.push(text.replace('\n', " "));
            }
        }
    }
    Ok(summaries)
}

/// Reads a scalar field off the report's `metrics` block ([METRICS-REPO]).
pub(crate) fn metric_field<'a>(report: &'a Value, name: &str) -> &'a Value {
    field(field(report, "metrics"), name)
}

/// `metrics.per_file` rows, or an empty slice when absent.
pub(crate) fn per_file_metrics(report: &Value) -> &[Value] {
    metric_field(report, "per_file")
        .as_array()
        .map_or_default(Vec::as_slice)
}

/// The `metrics.per_file` row for exactly `path`, or why the report has none.
pub(crate) fn per_file_row<'a>(report: &'a Value, path: &str) -> Result<&'a Value> {
    per_file_metrics(report)
        .iter()
        .find(|row| field(row, "path").as_str() == Some(path))
        .ok_or_else(|| anyhow!("no per-file metric row for {path}: {report:#}"))
}

/// Line-set cardinality as the `u64` the wire metric uses.
pub(crate) fn line_count(lines: &BTreeSet<u64>) -> u64 {
    u64::try_from(lines.len()).unwrap_or(u64::MAX)
}

/// [METRICS-REPO] Source lines covered by visible clones, excluding informational matches.
pub(crate) fn visible_duplicated_lines(report: &Value) -> BTreeMap<String, BTreeSet<u64>> {
    let mut per_file: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
    for cluster in clone_findings(report) {
        for occurrence in occurrences(&cluster) {
            if occurrence_is_hidden(occurrence) {
                continue;
            }
            let Some(path) = field(occurrence, "path").as_str() else {
                continue;
            };
            let start = field(occurrence, "start_line").as_u64().unwrap_or(0);
            let end = field(occurrence, "end_line").as_u64().unwrap_or(0);
            let entry = per_file.entry(path.to_owned()).or_default();
            for line in start..=end {
                let _inserted = entry.insert(line);
            }
        }
    }
    per_file
}

/// Total lines the report's visible clusters cover across every file — the
/// repo-level `duplicated_loc` the metric must report ([METRICS-REPO]).
pub(crate) fn visible_duplicated_loc(report: &Value) -> u64 {
    visible_duplicated_lines(report)
        .values()
        .map(line_count)
        .sum()
}

/// Asserts exactly `files` carry a duplicated line ([METRICS-REPO] per-file
/// view); `why` says what any other file here would mean. The repo total
/// cannot say *which* file earned it, so this is the path-level half of
/// every "the family was suppressed" pin.
pub(crate) fn assert_only_files_carry_duplicated_lines(report: &Value, files: &[&str], why: &str) {
    let counted: BTreeSet<String> = visible_duplicated_lines(report).into_keys().collect();
    assert_eq!(
        counted,
        owned_file_set(files),
        "{why}: {lines:#?}",
        lines = visible_cluster_lines(report),
    );
}

/// One `id [bucket] path Lstart-end, ...` line per visible cluster — the
/// complete published surface a full-set regression asserts against, so a
/// mis-scoped view cannot hide behind a marker-based spot check.
pub(crate) fn visible_cluster_lines(report: &Value) -> Vec<String> {
    clusters(report)
        .iter()
        .map(|cluster| {
            let spans: Vec<String> = occurrences(cluster)
                .iter()
                .map(|occurrence| {
                    format!(
                        "{} L{}-{}",
                        field(occurrence, "path").as_str().unwrap_or("?"),
                        field(occurrence, "start_line").as_u64().unwrap_or(0),
                        field(occurrence, "end_line").as_u64().unwrap_or(0),
                    )
                })
                .collect();
            format!(
                "{} [{}] {}",
                field(cluster, "id").as_str().unwrap_or("?"),
                cluster_kind(cluster),
                spans.join(", ")
            )
        })
        .collect()
}

/// Asserts the cluster's occurrences are exactly `spans` in `file`, in line
/// order. Anything wider has lumped in code that is not duplicated;
/// anything narrower has published a fragment of the authored declaration
/// instead of the declaration ([PIPELINE-CLUSTER-EXACT-SCOPE]).
pub(crate) fn assert_occurrence_extents(
    cluster: &Value,
    file: &str,
    spans: &[RangeInclusive<u64>],
) -> Result<()> {
    let mut extents: Vec<(String, u64, u64)> = occurrences(cluster)
        .iter()
        .map(|occurrence| {
            Ok((
                occurrence_path(occurrence)?.to_owned(),
                field(occurrence, "start_line")
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("start_line missing: {occurrence:#}"))?,
                field(occurrence, "end_line")
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("end_line missing: {occurrence:#}"))?,
            ))
        })
        .collect::<Result<_>>()?;
    extents.sort();
    let expected: Vec<(String, u64, u64)> = spans
        .iter()
        .map(|lines| (file.to_owned(), *lines.start(), *lines.end()))
        .collect();
    assert_eq!(
        extents, expected,
        "each occurrence is the authored declaration, never its container \
         and never a fragment of it: {cluster:#}"
    );
    Ok(())
}

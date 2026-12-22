//! Cluster-level queries over a rendered JSON report: kind labels,
//! spans, file sets and the bucketed-clone assertions.

use super::*;

/// [CLONE-KIND-LABELS] The wire spelling of the cluster kind every member
/// of which is byte-identical to the canonical occurrence.
pub(crate) const IDENTICAL_KIND: &str = "identical";
/// [CLONE-KIND-LABELS] The title every surface renders for that kind.
pub(crate) const IDENTICAL_TITLE: &str = "Identical code";
/// [CLONE-KIND-LABELS] The wire spelling of the renamed / near-copy kind.
pub(crate) const NEARLY_IDENTICAL_KIND: &str = "nearly_identical";
/// [CLONE-KIND-LABELS] The title every surface renders for that kind.
pub(crate) const NEARLY_IDENTICAL_TITLE: &str = "Nearly identical code";
/// [CLONE-KIND-LABELS] The wire spelling of the equivalent-behaviour kind:
/// the same work implemented with different code (Type-4).
pub(crate) const SAME_BEHAVIOR_KIND: &str = "same_behavior";
/// [CLONE-KIND-LABELS] The title every surface renders for that kind.
pub(crate) const SAME_BEHAVIOR_TITLE: &str = "Same behavior, different code";
/// [CLONE-KIND-LABELS] The wire spelling of the informational non-clone
/// kind: matching shape carrying no or negligible shared content.
pub(crate) const STRUCTURAL_ONLY_KIND: &str = "structural_only";
/// [CLONE-KIND-LABELS] The title every surface renders for that kind.
pub(crate) const STRUCTURAL_ONLY_TITLE: &str = "Same shape, different content";
/// [CLONE-KIND-LABELS] The wire spelling of the more heavily edited
/// established-copy kind. The machine key keeps the legacy spelling; the
/// human title is "Similar code".
pub(crate) const LOOSELY_SIMILAR_KIND: &str = "loosely_similar";
/// [CLONE-KIND-LABELS] The title every surface renders for that kind.
pub(crate) const LOOSELY_SIMILAR_TITLE: &str = "Similar code";

/// [CLONE-KIND-FOLD] The kind the engine folded for `cluster`, or `""`
/// when the report omits it so the assertion trips with the JSON printed.
pub(crate) fn cluster_kind(cluster: &Value) -> &str {
    field(cluster, "kind").as_str().unwrap_or_default()
}

/// [METRICS-TOTAL-INCLUDE] The `metrics.per_kind` row for `kind`, or
/// `None` when the report carries no such row — so a missing row fails
/// the assertion with the full JSON printed rather than a null panic.
pub(crate) fn per_kind_row(report: &Value, kind: &str) -> Option<Value> {
    metric_field(report, "per_kind")
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|row| field(row, "kind").as_str() == Some(kind))
                .cloned()
        })
}

/// Length of a named array-valued field, or `0` when missing / non-array (so
/// the assertion trips with the full JSON printed rather than panicking).
pub(crate) fn array_len(value: &Value, name: &str) -> usize {
    field(value, name).as_array().map_or(0, Vec::len)
}

/// Copies every top-level entry in `src` into a freshly created `dst`. Used
/// by tests that need a mutable scan root seeded from an immutable fixture.
pub(crate) fn seed(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        // Source files only. A fixture directory can pick up a nested
        // `.deslop/` output directory ([OUTPUT-DIR]) from a stray run, and
        // `fs::copy` on a directory fails outright — seeding must not be
        // hostage to whatever else happens to be sitting there.
        if !entry.file_type()?.is_file() {
            continue;
        }
        let _bytes = fs::copy(entry.path(), dst.join(entry.file_name()))?;
    }
    Ok(())
}

/// The `clusters` array of a report, or an empty slice when absent.
pub(crate) fn clusters(report: &Value) -> &[Value] {
    report
        .get("clusters")
        .and_then(Value::as_array)
        .map_or_default(Vec::as_slice)
}

/// The `occurrences` array of a cluster, or an empty slice when absent.
pub(crate) fn occurrences(cluster: &Value) -> &[Value] {
    cluster
        .get("occurrences")
        .and_then(Value::as_array)
        .map_or_default(Vec::as_slice)
}

/// A cluster's stable `id`, or `"?"` when absent.
/// The 1-indexed `(start_line, end_line)` one reported occurrence
/// covers. Line numbers, not byte offsets, so a failing assertion names
/// the physical rows a reader can open.
pub(crate) fn occurrence_line_span(occurrence: &Value) -> (u64, u64) {
    (
        field(occurrence, "start_line").as_u64().unwrap_or(0),
        field(occurrence, "end_line").as_u64().unwrap_or(0),
    )
}

/// Every occurrence's line span within one cluster, in report order.
pub(crate) fn cluster_line_spans(cluster: &Value) -> Vec<(u64, u64)> {
    occurrences(cluster)
        .iter()
        .map(occurrence_line_span)
        .collect()
}

/// Every occurrence's line span across every visible cluster, in report
/// order.
pub(crate) fn report_line_spans(report: &Value) -> Vec<(u64, u64)> {
    clusters(report)
        .iter()
        .flat_map(occurrences)
        .map(occurrence_line_span)
        .collect()
}

pub(crate) fn cluster_id(cluster: &Value) -> &str {
    field(cluster, "id").as_str().unwrap_or("?")
}

/// A cluster's occurrence count, or `0` when absent. The wire carries
/// the count as `occurrence_count` (visible membership) with
/// `occurrences_total` alongside; `size` was removed with the bucket
/// surface.
pub(crate) fn cluster_size(cluster: &Value) -> u64 {
    field(cluster, "occurrence_count").as_u64().unwrap_or(0)
}

/// Number of clusters the report rendered — the [METRICS-REPO] visible set.
pub(crate) fn cluster_count(report: &Value) -> usize {
    array_len(report, "clusters")
}

/// True when `value` lies within `1e-9` of `target`. Lets a test pin an
/// exact signal value (typically `0.0` or `1.0`) without tripping
/// the float-equality lint or carrying its own epsilon.
pub(crate) fn approx(value: f64, target: f64) -> bool {
    (value - target).abs() <= 1e-9
}

/// The sorted, de-duplicated bare file names a cluster's occurrences span.
pub(crate) fn cluster_file_set(cluster: &Value) -> BTreeSet<String> {
    occurrence_files(cluster).into_iter().collect()
}

/// `files` as the set of owned names an occurrence-file set is compared
/// against.
pub(crate) fn owned_file_set(files: &[&str]) -> BTreeSet<String> {
    files.iter().map(|name| (*name).to_owned()).collect()
}

/// Every visible cluster holding an occurrence in any of `files`, by
/// bare file name, in report order.
pub(crate) fn clusters_over<'a>(report: &'a Value, files: &[&str]) -> Vec<&'a Value> {
    clusters(report)
        .iter()
        .filter(|cluster| {
            occurrence_files(cluster)
                .iter()
                .any(|file| files.contains(&file.as_str()))
        })
        .collect()
}

/// True when `cluster` has an occurrence in every one of `files`, matched
/// by bare file name. The one place a suite asks "is this the cross-file
/// clone I mean?".
pub(crate) fn cluster_covers_files(cluster: &Value, files: &[&str]) -> bool {
    let present = cluster_file_set(cluster);
    files.iter().all(|name| present.contains(*name))
}

/// The first cluster whose occurrences cover every name in `files`, or
/// `None`. Lets a test target the specific cross-file clone it cares about
/// regardless of report ordering or unrelated clusters.
pub(crate) fn cluster_spanning<'a>(report: &'a Value, files: &[&str]) -> Option<&'a Value> {
    clusters(report)
        .iter()
        .find(|cluster| cluster_covers_files(cluster, files))
}

/// True when any occurrence of `cluster` sits in a file whose reported
/// path ends with `file_name`. Suffix matching, so a suite naming the
/// bare file matches it wherever the fixture nests it.
pub(crate) fn cluster_touches(cluster: &Value, file_name: &str) -> bool {
    occurrence_paths(cluster)
        .iter()
        .any(|path| path.ends_with(file_name))
}

/// True when any *visible* cluster in the report touches `file_name` —
/// the question every "this file must (not) be reported" pin asks.
pub(crate) fn report_touches(report: &Value, file_name: &str) -> bool {
    clusters(report)
        .iter()
        .any(|cluster| cluster_touches(cluster, file_name))
}

/// True when one cluster's occurrences cover both files — the shape a
/// cross-file clone has, and the shape a suppressed family must not.
pub(crate) fn cluster_spans(cluster: &Value, left: &str, right: &str) -> bool {
    cluster_touches(cluster, left) && cluster_touches(cluster, right)
}

/// True when any visible cluster spans both files. Hidden clusters are
/// dropped before serialisation, so every cluster considered here is one
/// a human is actually shown.
pub(crate) fn report_spans(report: &Value, left: &str, right: &str) -> bool {
    clusters(report)
        .iter()
        .any(|cluster| cluster_spans(cluster, left, right))
}

/// Like [`cluster_spanning`] but fails the test with the full report when
/// no matching cluster exists, so the failure message is actionable.
pub(crate) fn expect_cluster_spanning<'a>(report: &'a Value, files: &[&str]) -> Result<&'a Value> {
    cluster_spanning(report, files)
        .ok_or_else(|| anyhow!("expected a clone spanning {files:?}: {report:#}"))
}

/// Drives `deslop` over `fixture_dir` at `min_nodes` and asserts the
/// cross-file clone spanning `files` exists with `structural == 1.0`, the
/// expected `bucket`, and the token signal that bucket implies: a full
/// token signal for `identical` / `nearly_identical`, a near-zero one for
/// the structural-only routing (#134). Centralises the renamed-clone
/// assertion every per-feature E2E test would otherwise repeat.
///
/// The bucket labels are gone from the wire; what remains provable is
/// the byte-level truth the labels used to proxy: `byte_identical`
/// asserts the clone's occurrences are byte-identical text, `false`
/// asserts they are not (a rename/near-miss). Either way the cluster is
/// asserted to be admitted, visible, mass-honest, and free of any
/// pair-only surface ([PIPELINE-CLUSTER-CLOSURE]).
pub(crate) fn assert_bucketed_clone(
    fixture_dir: &str,
    min_nodes: u32,
    files: &[&str],
    byte_identical: bool,
) -> Result<()> {
    let scan_root = fixture(fixture_dir);
    let report = run_report(&scan_root, min_nodes)?;
    let clone = expect_cluster_spanning(&report, files)?;
    signals::assert_structural_only_contract(clone, fixture_dir);
    signals::assert_no_pair_surface_on_cluster(clone, fixture_dir);
    assert_eq!(
        signals::has_verbatim_pair(&scan_root, clone)?,
        byte_identical,
        "{fixture_dir}: the fixture bytes determine whether the clone is a \
         verbatim copy (identical) or a byte-distinct rename — the report \
         must carry the clone either way, and the byte truth must match: \
         {report:#}"
    );
    Ok(())
}

/// One fixture directory holding a single two-file clone, with the
/// `min-nodes` it is scanned at: a row of the table a feature suite walks.
pub(crate) struct ClonedPair {
    /// The fixture directory under `tests/fixtures`.
    pub(crate) fixture: &'static str,
    /// `min-nodes` the fixture is scanned at.
    pub(crate) min_nodes: u32,
    /// The bare file names the clone spans.
    pub(crate) files: [&'static str; 2],
}

/// A [`ClonedPair`] row.
pub(crate) const fn cloned_pair(
    fixture: &'static str,
    min_nodes: u32,
    files: [&'static str; 2],
) -> ClonedPair {
    ClonedPair {
        fixture,
        min_nodes,
        files,
    }
}

/// [`assert_bucketed_clone`] as a byte-distinct (renamed or edited) copy
/// for every pair in `table`, in order: the one assertion every language
/// feature suite makes of each fixture it owns.
pub(crate) fn assert_renamed_pairs(table: &[ClonedPair]) -> Result<()> {
    for ClonedPair {
        fixture,
        min_nodes,
        files,
    } in table
    {
        assert_bucketed_clone(fixture, *min_nodes, files, false)?;
    }
    Ok(())
}

/// [PIPELINE-DETERMINISM] Two CLI runs over one corpus publish the same
/// clusters: `(id, occurrence count, mass)` in report order, the identity a
/// consumer holds across sessions.
pub(crate) fn assert_same_clusters_across_runs(fixture_name: &str, min_nodes: u32) -> Result<()> {
    let identities = || -> Result<Vec<(String, u64, u64)>> {
        let report = run_fixture_report(fixture_name, min_nodes)?;
        Ok(clusters(&report)
            .iter()
            .map(|cluster| {
                let mass = field(cluster, "mass").as_u64().unwrap_or(0);
                (cluster_id(cluster).to_owned(), cluster_size(cluster), mass)
            })
            .collect())
    };
    let first = identities()?;
    assert!(!first.is_empty(), "{fixture_name} must report a cluster");
    assert_eq!(first, identities()?, "{fixture_name} changed between runs");
    Ok(())
}

/// Scans `fixture_name` and asserts it publishes nothing; `why` says what
/// makes its shape scaffolding.
pub(crate) fn assert_publishes_nothing(
    fixture_name: &str,
    min_nodes: u32,
    why: &str,
) -> Result<()> {
    let report = run_report(&fixture(fixture_name), min_nodes)?;
    assert_eq!(cluster_count(&report), 0, "{why}: {report:#}");
    Ok(())
}

/// Whether some visible cluster touches `needle` and spans both paths.
pub(crate) fn clone_spans_both_files(
    report: &Value,
    scan_root: &Path,
    needle: &str,
    left_path: &str,
    right_path: &str,
) -> Result<bool> {
    clusters(report).iter().try_fold(false, |found, cluster| {
        let paths = occurrence_paths(cluster);
        let texts = occurrence_texts(scan_root, cluster)?;
        let touches = texts.iter().any(|text| text.contains(needle));
        let left = paths.iter().any(|path| path.contains(left_path));
        let right = paths.iter().any(|path| path.contains(right_path));
        Ok::<bool, anyhow::Error>(found || (touches && left && right))
    })
}

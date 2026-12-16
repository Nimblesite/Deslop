//! Diff-scoped reporting end-to-end ([CLI-ARG-DIFF],
//! [OUTPUT-SCHEMA-DIFF-TAGS], [METRICS-DIFF-SCOPE],
//! [CLI-ARG-ONLY-CHANGED]).
//!
//! Drives the CLI against `tests/fixtures/diff-scope`, which models the
//! CI flow: the working directory is the repository root, the scan root
//! is the `repo/` subdirectory, and the committed patches carry
//! git-style `a/` / `b/` prefixes with repo-root-relative paths. The
//! diff introduces one wholly-new clone pair (`fresh_a` / `fresh_b`),
//! adds one copy of an untouched helper (`caller.rs` cloning
//! `helper.rs`), leaves one legacy pair untouched (`legacy_a` /
//! `legacy_b`), and names one file outside the scan root
//! (`docs/notes.md`) that ingest must ignore.

use std::{fs, path::Path};

use anyhow::Context as _;
use serde_json::Value;

use crate::common::{
    assert_contains, assert_not_contains, clusters, diff_scope::*, field, fixture, load_json,
    occurrences, signals::has_verbatim_pair, Result,
};

/// The HTML page's banner follows the governing diff gate, `verdict` being
/// `ok` or `breached`, so the page agrees with the process exit code.
fn assert_html_banner(output: &Path, verdict: &str) -> Result<()> {
    let html = fs::read_to_string(output.with_extension("html"))?;
    assert_contains(
        &html,
        &format!("metrics-banner metrics-banner--{verdict}"),
        "the HTML banner follows the governing diff gate",
    );
    assert_contains(
        &html,
        &format!("diff threshold 0.00% ({verdict})"),
        "the HTML banner names the governing diff verdict",
    );
    Ok(())
}

/// The tagged cluster spanning `paths`: `tags` as
/// `[intersects_diff, is_newly_introduced, in_diff]` for the cluster and
/// every occurrence, and a byte-identical pair (`copy_why` says which).
fn tagged_pair<'a>(
    report: &'a Value,
    scan_root: &Path,
    paths: &[&str; 2],
    tags: [bool; 3],
    in_diff_why: &str,
    copy_why: &str,
) -> Result<&'a Value> {
    let [intersects, newly_introduced, in_diff] = tags;
    let cluster = cluster_with_paths(report, paths)?;
    assert_eq!(field(cluster, "intersects_diff"), intersects);
    assert_eq!(field(cluster, "is_newly_introduced"), newly_introduced);
    assert!(
        has_verbatim_pair(scan_root, cluster)?,
        "{copy_why}: {cluster:#}"
    );
    for path in paths {
        assert_eq!(
            field(occurrence_at(cluster, path)?, "in_diff"),
            in_diff,
            "{in_diff_why}"
        );
    }
    Ok(cluster)
}

// [OUTPUT-SCHEMA-DIFF-TAGS] Without --diff, no diff field may appear —
// per-run optionality means field absence, not `null` noise.
#[test]
fn no_diff_run_omits_every_diff_field() -> Result<()> {
    let (report, output, _tmp) = run_ok(&[])?;
    assert_eq!(clusters(&report).len(), 3, "fixture yields three clusters");
    let raw = fs::read_to_string(output.with_extension("json"))?;
    for key in [
        "in_diff",
        "intersects_diff",
        "is_newly_introduced",
        "clusters_outside_diff",
        "duplicated_added_loc",
    ] {
        assert!(
            !raw.contains(key),
            "report without --diff must not carry {key}: {raw}"
        );
    }
    assert!(
        field(&report, "metrics").get("diff").is_none(),
        "metrics.diff must be absent without --diff"
    );
    Ok(())
}

// [OUTPUT-SCHEMA-DIFF-TAGS] + [METRICS-DIFF-SCOPE]: the four
// populations tag correctly and the added-line metrics are transparent
// recomputations of the report's own occurrence evidence.
#[test]
fn diff_tags_the_four_populations_and_metrics_add_up() -> Result<()> {
    let (baseline, _base_out, _tmp_a) = run_ok(&[])?;
    let (report, _output, _tmp_b) = run_ok(&["--diff", "patches/change.patch"])?;
    let scan_root = fixture("diff-scope").join("repo");
    assert_eq!(clusters(&report).len(), 3, "tagging never drops clusters");

    // The bucket label is gone from the mass-only wire; the byte truth is
    // the copied pair's identity ([PIPELINE-CLUSTER-CLOSURE]).
    let _fresh = tagged_pair(
        &report,
        &scan_root,
        &["src/fresh_a.rs", "src/fresh_b.rs"],
        [true; 3],
        "the fresh pair is wholly added",
        "the fresh pair is a byte-identical copy",
    )?;

    let mixed = cluster_with_paths(&report, &["src/helper.rs", "src/caller.rs"])?;
    assert_eq!(field(mixed, "intersects_diff"), true);
    assert_eq!(
        field(mixed, "is_newly_introduced"),
        false,
        "one occurrence predates the diff, so the cluster is not newly introduced"
    );
    assert_eq!(
        field(occurrence_at(mixed, "src/caller.rs")?, "in_diff"),
        true
    );
    assert_eq!(
        field(occurrence_at(mixed, "src/helper.rs")?, "in_diff"),
        false
    );

    let _legacy = tagged_pair(
        &report,
        &scan_root,
        &["src/legacy_a.rs", "src/legacy_b.rs"],
        [false; 3],
        "the legacy pair predates the diff",
        "the legacy pair is a byte-identical copy",
    )?;

    let diff_metrics = field(field(&report, "metrics"), "diff");
    assert_eq!(
        field(diff_metrics, "added_loc"),
        ADDED_LOC,
        "37 added code lines inside the scan root; docs/notes.md's 2 lines excluded"
    );
    let duplicated_added = field(diff_metrics, "duplicated_added_loc")
        .as_u64()
        .context("duplicated_added_loc")?;
    assert_eq!(
        duplicated_added,
        rederive_duplicated_added(&report)?,
        "duplicated_added_loc must equal the occurrence-evidence recomputation"
    );
    assert!(
        duplicated_added >= 24,
        "both fresh files are entirely duplicated added code, got {duplicated_added}"
    );
    let percent = field(diff_metrics, "duplication_percent")
        .as_f64()
        .context("duplication_percent")?;
    let expected =
        100.0 * f64::from(u32::try_from(duplicated_added)?) / f64::from(u32::try_from(ADDED_LOC)?);
    assert!(
        (percent - expected).abs() < 1e-9,
        "diff percent {percent} must be 100*{duplicated_added}/{ADDED_LOC}"
    );
    assert_eq!(
        field(field(diff_metrics, "threshold"), "source"),
        "none",
        "no gate rerouting without --only-changed"
    );

    assert_eq!(
        mechanical_metrics(&baseline),
        mechanical_metrics(&report),
        "--diff must never change the mechanical metrics"
    );
    assert_eq!(
        id_set(&baseline),
        id_set(&report),
        "--diff must never change cluster identity"
    );
    Ok(())
}

// [CLI-ARG-ONLY-CHANGED]: the legacy cluster is filtered, counted, and
// the renderers speak the delta language.
#[test]
fn only_changed_filters_untouched_clusters_and_renders_the_delta() -> Result<()> {
    let (full, _full_out, _tmp_a) = run_ok(&["--diff", "patches/change.patch"])?;
    let (output, stderr, _tmp) =
        run_code(&["--diff", "patches/change.patch", "--only-changed"], 0)?;
    let report = load_json(&output.with_extension("json"))?;

    assert_eq!(
        clusters(&report).len(),
        2,
        "the untouched legacy cluster is omitted"
    );
    assert_eq!(field(&report, "clusters_outside_diff"), 1);
    for cluster in clusters(&report) {
        assert_eq!(
            field(cluster, "intersects_diff"),
            true,
            "every surviving cluster intersects the diff: {cluster:#}"
        );
    }
    let all_paths: Vec<&str> = clusters(&report)
        .iter()
        .flat_map(occurrences)
        .filter_map(|occ| occ.get("path").and_then(Value::as_str))
        .collect();
    assert!(
        !all_paths.iter().any(|path| path.contains("legacy")),
        "no legacy path may survive --only-changed: {all_paths:?}"
    );
    // [METRICS-REPO] through [METRICS-DIFF-SCOPE]: the banner count
    // follows the filtered body, the repo-wide count stays recoverable
    // as clusters_total + clusters_outside_diff, and every line metric
    // is untouched by filtering.
    let mut full_metrics = mechanical_metrics(&full);
    let mut filtered_metrics = mechanical_metrics(&report);
    assert_eq!(field(&filtered_metrics, "clusters_total"), 2);
    assert_eq!(field(&full_metrics, "clusters_total"), 3);
    for metrics in [&mut full_metrics, &mut filtered_metrics] {
        if let Some(map) = metrics.as_object_mut() {
            let _removed = map.remove("clusters_total");
        }
    }
    assert_eq!(
        full_metrics, filtered_metrics,
        "--only-changed filters clusters, never the line metrics"
    );
    let surviving = id_set(&report);
    assert!(
        surviving.is_subset(&id_set(&full)),
        "filtered ids must be a subset of the full run's ids"
    );
    assert_contains(
        &stderr,
        "1 group(s) newly introduced by this diff, 1 cross-file with untouched code",
        "stderr summary must lead with the four-figure delta",
    );

    let text = fs::read_to_string(output.with_extension("txt"))?;
    assert_contains(
        &text,
        "delta: 2 cluster(s) intersect the diff — 1 newly introduced, \
             1 cross-file with untouched code; 1 untouched cluster(s) omitted",
        "text report must carry the four-figure delta summary",
    );
    assert!(
        text.contains("[in diff]") && text.contains("[existing]"),
        "text report must badge occurrences: {text}"
    );
    let html = fs::read_to_string(output.with_extension("html"))?;
    assert_contains(
        &html,
        "in-diff",
        "html cards must carry the in-diff class: missing from html output",
    );
    assert!(
        html.contains("[in diff]") && html.contains("[existing]"),
        "html must badge occurrences through the shared renderer"
    );
    Ok(())
}

// [METRICS-DIFF-SCOPE] + [EXIT-CODES]: under --only-changed the gate
// reads the diff-scoped percentage, so legacy debt cannot fail a
// pre-merge check — and new duplication still does.
#[test]
fn only_changed_gate_reads_the_diff_percentage() -> Result<()> {
    // Clean diff over a legacy-heavy repo: repo gate breached, run passes.
    let (output, clean_stderr, _tmp) = run_code(
        &[
            "--diff",
            "patches/empty.patch",
            "--only-changed",
            "--fail-over",
            "0",
        ],
        0,
    )?;
    let report = load_json(&output.with_extension("json"))?;
    let metrics = field(&report, "metrics");
    assert_eq!(
        field(field(metrics, "threshold"), "breached"),
        true,
        "the repo-wide verdict stays honest even when the diff gate passes"
    );
    assert_empty_diff_scope(&report);
    assert_eq!(
        field(field(diff_metrics(&report), "threshold"), "source"),
        "cli"
    );
    assert_eq!(clusters(&report).len(), 0, "an empty diff touches nothing");
    assert_eq!(field(&report, "clusters_outside_diff"), 3);
    assert_eq!(
        field(metrics, "clusters_total"),
        0,
        "the banner counts the filtered body ([METRICS-REPO])"
    );
    // [METRICS-DIFF-SCOPE]: a filtered-empty run must not claim the
    // codebase is clean while naming the legacy debt it omitted.
    assert_contains(
        &clean_stderr,
        "no diff-affected duplication — 3 untouched group(s) omitted",
        "the clean-diff summary names the diff scope, not the codebase",
    );
    assert_not_contains(
        &clean_stderr,
        "your codebase is clean",
        "a filtered-empty run must not claim the codebase is clean",
    );
    // The governing clean diff gate renders ok even though the repo
    // gate is breached — page and exit code agree.
    assert_html_banner(&output, "ok")?;

    // A diff that introduces duplication trips the same gate.
    let (output2, _breach_stderr, _tmp2) = run_code(
        &[
            "--diff",
            "patches/change.patch",
            "--only-changed",
            "--fail-over",
            "0",
        ],
        3,
    )?;
    let breached = load_json(&output2.with_extension("json"))?;
    let verdict = field(field(field(&breached, "metrics"), "diff"), "threshold");
    assert_eq!(field(verdict, "breached"), true);
    assert_eq!(field(verdict, "source"), "cli");
    assert_eq!(field(verdict, "percent"), 0.0);
    // The page must agree with exit 3: the governing diff gate breached.
    assert_html_banner(&output2, "breached")?;

    // Without --only-changed the repo-wide gate governs, diff or not.
    let _repo_gated = run_code(&["--diff", "patches/empty.patch", "--fail-over", "0"], 3)?;
    Ok(())
}

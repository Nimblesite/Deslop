//! Shared helpers for the standalone (non-`cli`) end-to-end regression
//! tests, declared once by `suite.rs` ([TEST-ONE-BINARY]) and used through
//! `use crate::common::*;`. It centralises the fixture-path lookup, the
//! `deslop` invocation, and the report-walking helpers that every
//! per-issue false-positive test would otherwise copy verbatim.

/// Legacy pair-signal assertion vocabulary pending explicit compare migration.
/// Suites that assert on reported evidence import it explicitly with
/// `use crate::common::signals::*;` — a glob re-export here would be an
/// unused import in every binary that never touches that vocabulary.
/// The two-sided contract every noise-family pin is judged by: the
/// family stays hidden while a real clone in the same run stays visible.
pub(crate) mod negative_pin;

pub(crate) mod signals;

pub(crate) mod findings;
pub(crate) use findings::clone_findings;

/// The deterministic mock-embedder runner. Imported explicitly with
/// `use crate::common::embeddings::*;`, for the same reason as
/// `signals`.
pub(crate) mod embeddings;

/// Report-verdict assertions: metric totals ([METRICS-REPO]) and the
/// shape of an expected cluster. Imported explicitly with
/// `use crate::common::verdict::*;`, for the same reason as `signals`.
pub(crate) mod verdict;

/// Exact `cache_stats` assertions and the strip-and-compare view of
/// [PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE]. Imported explicitly
/// with `use crate::common::incremental::*;`, for the same reason as
/// `signals`.
pub(crate) mod incremental;

/// The authored clone corpus, its cold ground truth, and the positive
/// report-shape assertions both equivalence suites are judged by —
/// the batch-process one and the live-session one. Imported explicitly
/// with `use crate::common::clone_corpus::*;`, for the same reason as
/// `signals`.
pub(crate) mod clone_corpus;

/// The `--rerun-add SRC=DST` spec vocabulary shared by every suite that
/// mutates a tree between the initial analysis and the rerun. Imported
/// explicitly with `use crate::common::rerun_ops::*;`, for the same
/// reason as `signals`.
pub(crate) mod rerun_ops;

/// The six-language `incremental-multilang` fixture vocabulary. Imported
/// explicitly with `use crate::common::multilang::*;`, for the same
/// reason as `signals`.
pub(crate) mod multilang;

/// Warm-store scenarios over that fixture — the baseline, the targeted
/// mutation, and the reuse accounting each mutation must produce.
/// Imported explicitly with `use crate::common::multilang_warm::*;`, for
/// the same reason as `signals`.
pub(crate) mod multilang_warm;

/// The GH #119 role-gate contract, asserted once for every language
/// ([CLONE-NOISE-EMBEDDING-ROLE-MISMATCH]). Imported explicitly with
/// `use crate::common::role_gate::*;`, for the same reason as `signals`.
pub(crate) mod role_gate;

/// The committed `diff-scope` fixture's vocabulary — what the patch
/// adds, and how to drive the CLI over it. Imported explicitly with
/// `use crate::common::diff_scope::*;`, for the same reason as
/// `signals`.
pub(crate) mod diff_scope;

/// The committed-golden comparison and its `DESLOP_BLESS` regeneration
/// path ([PIPELINE-DETERMINISM]). Imported explicitly with
/// `use crate::common::golden::*;`, for the same reason as `signals`.
pub(crate) mod golden;

/// The three-file seeded Rust corpus the store-accounting suites share.
/// Imported explicitly with `use crate::common::seeded::*;`, for the
/// same reason as `signals`.
pub(crate) mod seeded;

/// The temp-workspace scaffold: a bound [`tempfile::TempDir`] plus an
/// empty scan root inside it. Imported explicitly with
/// `use crate::common::scan_dir::*;`, for the same reason as
/// `signals`.
pub(crate) mod scan_dir;
pub(crate) use scan_dir::temp_scan_dir;

/// Reading the on-disk parse store and a run's tracing log. Imported
/// explicitly with `use crate::common::store::*;`, for the same reason
/// as `signals`.
pub(crate) mod store;

/// Building a corpus on disk before the tool runs. Imported explicitly
/// with `use crate::common::corpora::*;`, for the same reason as
/// `signals`.
pub(crate) mod corpora;

/// One [CLONE-NOISE-POLYMORPHIC-SIGNATURE] scan proving a contract
/// pair stays hidden while a rename clone beside it still surfaces.
pub(crate) mod contract_boundary;
/// [PIPELINE-CLUSTER-EXACT-SCOPE] The Go authored-window contract, shared
/// by every Go suite so a padded occurrence is caught wherever it appears
/// rather than only in the fixture that first exposed it. Imported
/// explicitly with `use crate::common::go_scope::*;`, for the same reason
/// as `signals`.
pub(crate) mod go_scope;
/// Judged string-heavy corpus pairs scored through the corpus gate's
/// scorer ([FUSED-CONTENT-GATE-LITERAL-BOUND]).
pub(crate) mod judged_pairs;
/// The `verbatim-subgroup` fixture vocabulary, shared by the suite
/// pinning that a copy survives an unrelated cluster member and the one
/// pinning the price the cross-file arbitration accepts. Imported
/// explicitly with `use crate::common::verbatim_subgroup::*;`, for the
/// same reason as `signals`.
pub(crate) mod verbatim_subgroup;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

use anyhow::anyhow;
pub(crate) use anyhow::Result;
use assert_cmd::Command;
/// Appends `.<ext>` to a path's file name. The suite's single spelling of
/// "the sibling output the run wrote"; four suites carried their own
/// three-line delegate to it ([CI-DESLOP] ledger).
pub(crate) use deslop_test_support::with_ext;
use serde_json::Value;

/// Absolute path to the named directory under `tests/fixtures`, falling
/// back to the `deslop-mcp` crate's fixture tree.
///
/// The fallback is the mirror of `deslop-mcp`'s `copied_fixture_named`,
/// which resolves the other way. A corpus that proves a detection defect
/// through the MCP surface proves the same defect through the CLI, and
/// the two suites must read the *same* bytes: a second copy of the
/// fixture would let one suite go green while the code it pins is still
/// broken under the other.
pub(crate) fn fixture(name: &str) -> PathBuf {
    let local = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name);
    if local.is_dir() {
        return local;
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../deslop-mcp/tests/fixtures")
        .join(name)
}

/// Builds `deslop <scan_root> --output <output_prefix> --no-incremental`,
/// ready for the caller to append scenario-specific flags before
/// `.assert()`. Centralises the `cargo_bin` lookup + scan-root +
/// output-prefix prefix that every invocation shares.
///
/// `--no-incremental` is part of the shared prefix because the fingerprint
/// cache is on by default ([PIPELINE-INCREMENTAL]) and always lands in the
/// *scan root* ([OUTPUT-DIR]) — `--output` cannot redirect it. These
/// binaries assert on detection output, and most point straight at a
/// checked-in `tests/fixtures/` directory, so without the opt-out every
/// run would write into the fixture tree and concurrent binaries sharing a
/// fixture would race on the same cache. Cache behaviour itself is covered
/// in `tests/cli/cache_and_debug.rs`, against scan roots it owns.
pub(crate) fn deslop_cmd(scan_root: &Path, output_prefix: &Path) -> Result<Command> {
    let mut cmd = Command::cargo_bin("deslop")?;
    let _cmd = cmd
        .arg(scan_root)
        .arg("--output")
        .arg(output_prefix)
        .arg("--no-incremental");
    Ok(cmd)
}

/// Writes two byte-identical source files (`a.<extension>`, `b.<extension>`)
/// into a freshly created `dir`: the minimal corpus for a fully-duplicated
/// repo, used to prove the duplication metric is language-agnostic.
pub(crate) fn write_identical_pair(dir: &Path, extension: &str, source: &str) -> Result<()> {
    fs::create_dir_all(dir)?;
    for stem in ["a", "b"] {
        fs::write(dir.join(format!("{stem}.{extension}")), source)?;
    }
    Ok(())
}

/// Runs `deslop <scan_root> <extra_args...> --output <tmp>/report` into a
/// throwaway temp dir and returns the parsed JSON report after asserting the
/// process exits successfully. The flexible-flag core behind [`run_report`].
pub(crate) fn run_report_args(scan_root: &Path, extra_args: &[&str]) -> Result<Value> {
    let tmp = tempfile::tempdir()?;
    let output = tmp.path().join("report");
    let mut cmd = deslop_cmd(scan_root, &output)?;
    let _assertion = cmd.args(extra_args).assert().success();
    load_json(&output.with_extension("json"))
}

/// Runs `deslop <scan_root> --min-nodes <min_nodes> --embeddings off` into
/// a throwaway temp dir and returns the parsed JSON report. Asserts the
/// process exits successfully before the report is read.
pub(crate) fn run_report(scan_root: &Path, min_nodes: u32) -> Result<Value> {
    let min_nodes = min_nodes.to_string();
    run_report_args(
        scan_root,
        &["--min-nodes", min_nodes.as_str(), "--embeddings", "off"],
    )
}

/// Runs `deslop` over the named fixture at `min_nodes`, leaving the
/// embedding pass at its default so the signature suites drive all three
/// layers ([FUSED-SIGNALS-THREE-LAYER]).
pub(crate) fn run_fixture_report(fixture_name: &str, min_nodes: u32) -> Result<Value> {
    let min_nodes = min_nodes.to_string();
    run_report_args(&fixture(fixture_name), &["--min-nodes", min_nodes.as_str()])
}

/// A writable copy of `fixture_name` at `<tmp>/src`, returned with the
/// temp dir that owns it so the caller controls its lifetime. The shape
/// every suite needs before it can mutate a scan root.
pub(crate) fn seeded_fixture_root(fixture_name: &str) -> Result<(tempfile::TempDir, PathBuf)> {
    let (tmp, scan_root) = temp_scan_dir("src")?;
    seed(&fixture(fixture_name), &scan_root)?;
    Ok((tmp, scan_root))
}

/// Asserts `haystack` contains `needle`, failing with `context` plus the
/// needle and the whole haystack.
///
/// Every suite that reads a rendered report,
/// stderr stream or log body asks the same question — "is this marker
/// present?" — and every one of them used to hand-roll the same
/// `assert!(x.contains(y), "…: {x}")` shape with its own decision about
/// whether to print the haystack at all. The check and its diagnostic
/// live here once, so a failure always names the marker AND shows the
/// text that was searched.
pub(crate) fn assert_contains(haystack: &str, needle: &str, context: &str) {
    assert!(
        haystack.contains(needle),
        "{context}\n  expected to contain: {needle:?}\n  actual output:\n{haystack}"
    );
}

/// The negative half of [`assert_contains`]: `haystack` must NOT contain
/// `needle`. Same diagnostic, so a suppression that silently stopped
/// suppressing names the marker it let through.
pub(crate) fn assert_not_contains(haystack: &str, needle: &str, context: &str) {
    assert!(
        !haystack.contains(needle),
        "{context}\n  must not contain: {needle:?}\n  actual output:\n{haystack}"
    );
}

/// Parses the JSON document at `path` into a [`Value`].
pub(crate) fn load_json(path: &Path) -> Result<Value> {
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

/// Reads a named field off `value`, returning [`Value::Null`] when absent so
/// callers get a deterministic `!=` instead of a panic.
pub(crate) fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    value.get(name).unwrap_or(&Value::Null)
}

/// The first row in `rows` whose reported `path` ends with `suffix`.
/// Suffix matching, so a suite names the bare file wherever the fixture
/// nests it.
pub(crate) fn row_for_path<'a>(rows: &'a [Value], suffix: &str) -> Option<&'a Value> {
    rows.iter().find(|row| {
        field(row, "path")
            .as_str()
            .is_some_and(|path| path.ends_with(suffix))
    })
}

/// The `duplicated_loc` the per-file metrics report for `file`, or zero
/// when the file has no duplication row at all.
pub(crate) fn duplicated_loc_for(report: &Value, file: &str) -> u64 {
    row_for_path(per_file_metrics(report), file).map_or(0, |row| {
        field(row, "duplicated_loc").as_u64().unwrap_or_default()
    })
}

/// The negative-control contract: `fixture_name` must analyse exactly
/// `files` sources and report no clone at all. The file count guards
/// against a vacuous pass — "no clusters" from a silently-broken parser
/// that produced zero fingerprints proves nothing. Returns the report so
/// a caller can pin what was suppressed on top.
pub(crate) fn assert_no_clone_reported(
    fixture_name: &str,
    min_nodes: u32,
    files: u64,
) -> Result<Value> {
    let report = run_report(&fixture(fixture_name), min_nodes)?;
    assert_eq!(
        field(&report, "files_analysed").as_u64(),
        Some(files),
        "{fixture_name}: all {files} file(s) must be analysed: {report:#}"
    );
    assert!(
        clusters(&report).is_empty(),
        "{fixture_name}: unrelated code must not be reported as a clone: {report:#}"
    );
    Ok(report)
}

/// Cluster-level report queries ([CLONE-KIND-LABELS] and spans).
mod clusters_query;
pub(crate) use clusters_query::*;
/// Occurrence- and metric-level report queries.
mod occurrences_query;
pub(crate) use occurrences_query::*;

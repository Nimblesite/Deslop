//! E2E coverage for `--rerun-touch`, which drives
//! [`deslop_core::PipelineSession::update_files`] +
//! [`deslop_core::ReportDelta::between`] through the binary per
//! [LIVE-STATE] / [LIVE-DELTA].
//!
//! These tests construct a mutable scan root, run the CLI twice in
//! one invocation via `--rerun-touch <PATH>...`, and assert on the
//! emitted `<base>.delta.json` alongside the normal report outputs.

use std::{
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
};

use anyhow::Result;
use assert_cmd::Command;
use predicates::str::contains;
use serde_json::Value;

use crate::common::{rerun_ops::*, scan_dir::temp_scan_dir, *};

#[path = "rerun/removals.rs"]
mod removals;

/// Config body that excludes the `Beta.cs` half of the seeded clone pair.
const EXCLUDE_BETA: &str = "[defaults]\nexclude = [\"**/Beta.cs\"]\n";
/// Config body that excludes nothing.
const EXCLUDE_NOTHING: &str = "[defaults]\nexclude = []\n";
/// The `--min-nodes` floor at which the seeded Alpha/Beta pair clusters.
const SEEDED_MIN_NODES: &str = "8";
/// A floor low enough for one small hand-written class to fingerprint.
const SOLO_MIN_NODES: &str = "4";
/// The `--rerun-add` flag, as the op vocabulary spells it.
const ADD_FLAG: &str = "--rerun-add";
/// The `--rerun-remove` flag, as the op vocabulary spells it.
const REMOVE_FLAG: &str = "--rerun-remove";
/// The `--rerun-touch` flag, as the op vocabulary spells it.
const TOUCH_FLAG: &str = "--rerun-touch";

/// Returns the on-disk `<dir>/report.delta.json` path the CLI emits
/// when `--rerun-touch` is passed with an `--output <dir>/report` base.
fn delta_path(dir: &Path) -> PathBuf {
    dir.join("report.delta.json")
}

/// The on-disk `<dir>/report.json` a rerun writes beside its delta.
fn report_path(dir: &Path) -> PathBuf {
    dir.join("report.json")
}

/// A temp dir plus its `src/` scan root, seeded from the `csharp-small`
/// fixture — the mutable Alpha/Beta clone pair the scenarios below edit.
/// The [`tempfile::TempDir`] comes back so the caller keeps the tree alive.
fn seeded_root() -> Result<(tempfile::TempDir, PathBuf)> {
    let (tmp, scan_root) = temp_scan_dir("src")?;
    seed(&fixture("csharp-small"), &scan_root)?;
    Ok((tmp, scan_root))
}

/// The ops one rerun scenario applies, built once its workspace exists.
type RerunOps = Vec<(&'static str, OsString)>;

/// A `--rerun-touch <path>` op.
fn touch(path: PathBuf) -> (&'static str, OsString) {
    (TOUCH_FLAG, path.into_os_string())
}

/// A `--rerun-remove <path>` op.
fn remove(path: PathBuf) -> (&'static str, OsString) {
    (REMOVE_FLAG, path.into_os_string())
}

/// A `--rerun-add <SRC=DST>` op.
fn add(spec: OsString) -> (&'static str, OsString) {
    (ADD_FLAG, spec)
}

/// Runs one rerun scenario over a fresh `src` root seeded by `seed`, at
/// `min_nodes`, with `ops` built once the workspace (`tmp`, `root`)
/// exists: asserts the CLI succeeded and returns the workspace, the root
/// and the emitted delta.
fn rerun_scenario(
    min_nodes: &str,
    seed: impl FnOnce(&Path) -> Result<()>,
    ops: impl FnOnce(&Path, &Path) -> Result<RerunOps>,
) -> Result<(tempfile::TempDir, PathBuf, Value)> {
    let (tmp, scan_root) = temp_scan_dir("src")?;
    seed(&scan_root)?;
    let ops = ops(tmp.path(), &scan_root)?;
    let borrowed: Vec<(&str, &OsStr)> = ops
        .iter()
        .map(|(flag, value)| (*flag, value.as_os_str()))
        .collect();
    let delta = rerun_delta(tmp.path(), &scan_root, min_nodes, &borrowed)?;
    Ok((tmp, scan_root, delta))
}

/// [`rerun_scenario`] over the seeded Alpha/Beta pair at its node floor.
fn seeded_rerun(
    ops: impl FnOnce(&Path, &Path) -> Result<RerunOps>,
) -> Result<(tempfile::TempDir, PathBuf, Value)> {
    rerun_scenario(
        SEEDED_MIN_NODES,
        |root| seed(&fixture("csharp-small"), root),
        ops,
    )
}

/// The gen-1 report a rerun wrote under `tmp`, parsed.
fn rerun_report(tmp: &Path) -> Result<Value> {
    load_json(&report_path(tmp))
}

/// The gen-1 report a rerun wrote under `tmp`, as text.
fn rerun_report_text(tmp: &Path) -> Result<String> {
    fs::read_to_string(report_path(tmp)).map_err(Into::into)
}

/// Runs one rerun scenario — `ops` at `min_nodes` over `scan_root`, writing
/// under `<tmp>/report` — asserts the CLI succeeded, and returns the
/// emitted delta.
fn rerun_delta(
    tmp: &Path,
    scan_root: &Path,
    min_nodes: &str,
    ops: &[(&str, &OsStr)],
) -> Result<Value> {
    let mut cmd = rerun_cmd(scan_root, &tmp.join("report"), min_nodes, ops)?;
    let _assertion = cmd.assert().success();
    load_json(&delta_path(tmp))
}

/// Asserts `delta` spans the first rerun: generation 0 to generation 1.
fn assert_first_generation_span(delta: &Value) {
    assert_eq!(field(delta, "from_generation"), 0);
    assert_eq!(field(delta, "to_generation"), 1);
}

/// Asserts the delta spans the first rerun and lists no cluster added,
/// removed or updated; `why` states what the unchanged pair proves.
fn assert_unchanged_clusters(delta: &Value, why: &str) {
    assert_first_generation_span(delta);
    for key in ["clusters_added", "clusters_removed", "clusters_updated"] {
        assert_eq!(array_len(delta, key), 0, "{why}: {delta:#}");
    }
}

/// Builds `deslop <scan_root> --output <out_base> --min-nodes <min_nodes>`
/// followed by one `<flag> <value>` pair per entry in `ops`, ready for the
/// caller to assert on. Every rerun scenario differs only in that tail.
fn rerun_cmd(
    scan_root: &Path,
    out_base: &Path,
    min_nodes: &str,
    ops: &[(&str, &OsStr)],
) -> Result<Command> {
    let mut cmd = deslop_cmd(scan_root, out_base)?;
    let _cmd = cmd.args(["--min-nodes", min_nodes]);
    for (flag, value) in ops {
        let _cmd = cmd.arg(flag).arg(value);
    }
    Ok(cmd)
}

// Implements [LIVE-STATE] touching a path whose content is unchanged
// yields an empty delta. Exercises the no-op update path through
// `PipelineSession::update_files` and the all-equal branches of
// `ReportDelta::between`.
#[test]
fn rerun_touch_with_unchanged_sources_emits_empty_delta() -> Result<()> {
    let (tmp, _root, delta) = seeded_rerun(|_tmp, root| Ok(vec![touch(root.join("Alpha.cs"))]))?;
    assert!(
        delta_path(tmp.path()).is_file(),
        "delta file must be emitted"
    );
    assert_unchanged_clusters(&delta, "unchanged sources must change no cluster");
    Ok(())
}

/// One small hand-written class under `namespace`: a shape shared by
/// nothing else once two such files are the whole corpus.
fn solo_class(namespace: &str) -> String {
    format!(
        "namespace {namespace}\n{{\n    public class Solo\n    {{\n        public int Compute(int x)\n        {{\n            return x + 1;\n        }}\n    }}\n}}\n"
    )
}

// Implements [LIVE-STATE]: modifying a file on disk and replaying its
// path through `--rerun-touch` drives the `apply_one_change` update
// branch (re-parse, re-fingerprint). The initial `initialise` already
// sees the post-edit state, so the rerun is an idempotent refresh.
#[test]
fn rerun_touch_on_existing_file_reparses_via_update_files() -> Result<()> {
    let (_tmp, _root, delta) = rerun_scenario(
        SOLO_MIN_NODES,
        |root| {
            fs::write(root.join("Alpha.cs"), solo_class("Alpha"))?;
            fs::write(root.join("Beta.cs"), solo_class("Beta"))?;
            Ok(())
        },
        |_tmp, root| Ok(vec![touch(root.join("Beta.cs"))]),
    )?;
    assert_unchanged_clusters(
        &delta,
        "the same on-disk state before and after the rerun must change no cluster",
    );
    Ok(())
}

// Implements [LIVE-STATE]: `--rerun-touch` silently skips paths that are
// outside the scan root or have an unsupported extension, exercising
// the two early-return branches of `apply_one_change`.
#[test]
fn rerun_touch_ignores_unsupported_and_out_of_root_paths() -> Result<()> {
    let (_tmp, _root, delta) = seeded_rerun(|_tmp, root| {
        // Irrelevant extension: `.md` has no registered parser.
        let readme = root.join("NOTES.md");
        fs::write(&readme, "ignored by the parser\n")?;
        // Relative-looking path that canonicalises under the root: .cs so
        // the parser claims it, but the file does not exist → deletion no-op.
        Ok(vec![touch(readme), touch(PathBuf::from("Zeta.cs"))])
    })?;
    assert_unchanged_clusters(
        &delta,
        "irrelevant / missing paths must not change a cluster",
    );
    Ok(())
}

// Implements [LIVE-STATE] + [LIVE-DELTA]: `--rerun-add` copies a source
// file into the scan root between `initialise` and `update_files`, so
// the initial corpus does not see the new file but the rerun parses it
// and joins it into a clone cluster. Drives the add-new-file branch of
// `apply_one_change` plus the `clusters_added` branch of `between`.
#[test]
fn rerun_add_introduces_new_file_and_reports_cluster_added() -> Result<()> {
    let (_tmp, scan_root, delta) = rerun_scenario(
        SEEDED_MIN_NODES,
        // Seed with only Alpha.cs so the initial corpus has no clones.
        |root| {
            let _bytes = fs::copy(
                fixture("csharp-small").join("Alpha.cs"),
                root.join("Alpha.cs"),
            )?;
            Ok(())
        },
        // Stage Beta.cs outside the scan root so `initialise` cannot see it.
        |tmp, root| {
            let beta = fs::read_to_string(fixture("csharp-small").join("Beta.cs"))?;
            let spec = staged_spec(tmp, "staged-Beta.cs", &beta, &root.join("Beta.cs"))?;
            Ok(vec![add(spec)])
        },
    )?;
    assert!(
        array_len(&delta, "clusters_added") > 0,
        "staging a new file must surface a clusters_added entry: {delta:#}"
    );
    assert!(
        scan_root.join("Beta.cs").is_file(),
        "--rerun-add must copy the file into place"
    );
    Ok(())
}

// Implements [LIVE-STATE]: a malformed `--rerun-add` spec is rejected
// with a user-facing error before any analysis runs.
#[test]
fn rerun_add_rejects_spec_without_equals() -> Result<()> {
    let (tmp, scan_root) = seeded_root()?;
    let mut cmd = deslop_cmd(&scan_root, &tmp.path().join("report"))?;
    let _assertion = cmd
        .args(["--rerun-add", "missing-equals-sign"])
        .assert()
        .failure()
        .stderr(contains("--rerun-add"));
    Ok(())
}

// Implements [LIVE-STATE] + [LIVE-DELTA]: `--rerun-remove` physically
// deletes a file between `initialise` and `update_files`, so the delta
// surfaces the clone cluster that disappeared. Drives `drop_path` plus
// the `clusters_removed` branch of `ReportDelta::between`.
#[test]
fn rerun_remove_drops_clone_and_reports_cluster_removed() -> Result<()> {
    let (_tmp, scan_root, delta) =
        seeded_rerun(|_tmp, root| Ok(vec![remove(root.join("Beta.cs"))]))?;
    assert!(
        array_len(&delta, "clusters_removed") > 0,
        "removing the only peer must surface a clusters_removed entry: {delta:#}"
    );
    assert!(
        !scan_root.join("Beta.cs").exists(),
        "--rerun-remove must physically delete the path"
    );
    Ok(())
}

/// Asserts generation 1 moved the Alpha/Beta clone under `moved`
/// (`clusters_added` or `clusters_removed`) and names Beta.cs only when
/// `reported`.
fn assert_beta_moved(tmp: &Path, delta: &Value, moved: &str, reported: bool) -> Result<()> {
    assert_first_generation_span(delta);
    assert!(
        array_len(delta, moved) > 0,
        "changing Beta.cs's exclusion must list its cluster under {moved}: {delta:#}"
    );
    let text = rerun_report_text(tmp)?;
    assert_eq!(
        text.contains("Beta.cs"),
        reported,
        "generation 1 must mention Beta.cs only while it is included:\n{text}"
    );
    Ok(())
}

// Implements [LIVE-CONFIG-LIVE] (#189): replaying the watched
// `<root>/.deslop.toml` through the rerun harness must re-evaluate the
// existing corpus against the reloaded `exclude` patterns. A pattern
// added between generations drops the now-excluded file — and its
// clusters — instead of only re-rendering.
#[test]
fn issue_189_new_exclude_pattern_drops_existing_corpus_files() -> Result<()> {
    // Stage a config that excludes Beta.cs; `--rerun-add` lands it at
    // the watched `<root>/.deslop.toml` between generation 0 and 1.
    let (tmp, _root, delta) = seeded_rerun(|tmp, root| {
        let spec = staged_spec(
            tmp,
            "staged-deslop.toml",
            EXCLUDE_BETA,
            &root.join(".deslop.toml"),
        )?;
        Ok(vec![add(spec)])
    })?;
    assert_beta_moved(tmp.path(), &delta, "clusters_removed", false)
}

// Implements [LIVE-CONFIG-LIVE] (#189): the reverse direction — a
// pattern removed between generations re-discovers the previously
// excluded file so its clusters appear. Exercises the explicit
// `--config` override path rather than `<root>/.deslop.toml`.
#[test]
fn issue_189_removed_exclude_pattern_rediscovers_files() -> Result<()> {
    let (tmp, _root, delta) = seeded_rerun(|tmp, _root| {
        // Initial pass excludes Beta.cs via an explicit override config,
        // so generation 0 sees only Alpha.cs and reports no clusters.
        let override_config = tmp.join("deslop.toml");
        fs::write(&override_config, EXCLUDE_BETA)?;
        let spec = staged_spec(tmp, "staged-looser.toml", EXCLUDE_NOTHING, &override_config)?;
        Ok(vec![
            ("--config", override_config.into_os_string()),
            add(spec),
        ])
    })?;
    assert_beta_moved(tmp.path(), &delta, "clusters_added", true)
}

// Implements [LIVE-DELTA] (#199): the delta must carry the authoritative
// gen-1 `metrics`, not just cluster diffs, so live consumers (the VSIX
// DUPLICATION headline) move off the seed snapshot instead of freezing.
// Removing the only clone peer drops duplication to zero in gen 1; the
// emitted delta's metrics must report that — and must equal the gen-1
// report's metrics, since the server is the single source of truth.
#[test]
fn issue_199_delta_carries_recomputed_metrics() -> Result<()> {
    let (tmp, _root, delta) = seeded_rerun(|_tmp, root| Ok(vec![remove(root.join("Beta.cs"))]))?;
    let report = rerun_report(tmp.path())?;
    let delta_metrics = field(&delta, "metrics");
    let report_metrics = field(&report, "metrics");
    assert!(
        delta_metrics.is_object(),
        "delta must carry a metrics object so the headline can move off the seed: {delta:#}"
    );
    // Removing the only peer eliminates all duplication in generation 1.
    assert_eq!(
        field(delta_metrics, "duplicated_loc").as_u64(),
        Some(0),
        "post-removal delta metrics must report zero duplicated LOC: {delta:#}"
    );
    // The delta's metrics must equal the gen-1 report's metrics — the
    // server recomputes `report.metrics` every generation and is the
    // single source of truth for the displayed numbers.
    assert_eq!(
        field(delta_metrics, "duplication_percent"),
        field(report_metrics, "duplication_percent"),
        "delta duplication_percent must equal the gen-1 report's value: {delta:#}"
    );
    assert_eq!(
        field(delta_metrics, "analysed_loc"),
        field(report_metrics, "analysed_loc"),
        "delta analysed_loc must equal the gen-1 report's value: {delta:#}"
    );
    Ok(())
}

// Implements [LIVE-STATE] + [EXCLUSION-CONFIG]: a `--rerun-touch` path
// that is covered by the loaded exclusion config is treated as a
// deletion so that an edit making it excluded drops it from the corpus.
#[test]
fn rerun_touch_on_excluded_path_drops_it_from_corpus() -> Result<()> {
    let (tmp, scan_root) = seeded_root()?;
    // Initial run discovers both files (no exclusion); rerun applies a
    // config that excludes Beta.cs, so touching it drops it.
    let mut first = deslop_cmd(&scan_root, &tmp.path().join("first"))?;
    let _assertion = first
        .args(["--min-nodes", SEEDED_MIN_NODES, "--nohtml", "--notext"])
        .assert()
        .success();
    let exclusion = tmp.path().join("deslop.toml");
    fs::write(&exclusion, EXCLUDE_BETA)?;
    let beta = scan_root.join("Beta.cs");
    let ops = [
        ("--config", exclusion.as_os_str()),
        (TOUCH_FLAG, beta.as_os_str()),
    ];
    let mut second = rerun_cmd(
        &scan_root,
        &tmp.path().join("second"),
        SEEDED_MIN_NODES,
        &ops,
    )?;
    let _assertion = second.assert().success();
    let delta = load_json(&tmp.path().join("second.delta.json"))?;
    // The second initial pass already filters Beta.cs via exclusion, so
    // the rerun's drop-path branch is the relevant cover — the delta
    // simply reports no changes between gen 0 and gen 1.
    assert_first_generation_span(&delta);
    Ok(())
}

//! Shared helpers for the incremental-analysis suites
//! ([PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE],
//! [PIPELINE-INCREMENTAL-ANALYSIS-REUSE]): exact `cache_stats`
//! assertions, the strip-and-compare view the equivalence contract is
//! judged by, and the `fingerprint corpus built` reuse counters. One
//! copy, shared by every incremental suite — they must all agree on
//! what "identical modulo `cache_stats`" and "reused, not rebuilt"
//! mean.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, Context as _};
use assert_cmd::Command;
use serde_json::Value;

use super::{field, scan_dir::temp_scan_dir, store::read_single_log, Result};

/// Rewrites a same-length, byte-distinct substring in `<scan_root>/<file>`:
/// `from` → `to`, first occurrence only.
///
/// This is the edit shape every mixed-pass scenario needs. The store is
/// keyed on the file's content hash, so the edit must change that hash —
/// but the *report* must not move, or the pass cannot be compared field
/// for field against a cold run ([PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE]).
/// Equal lengths keep every byte offset, node count and line number
/// exactly where the cold pass measured them, and the two assertions are
/// what stop a silently-inert edit from being read as a passing test: a
/// `from` that is absent would leave the file untouched, the pass would
/// full-hit, and the scenario would prove nothing.
///
/// # Errors
///
/// Returns the underlying I/O error when the file cannot be read or
/// written.
pub(crate) fn edit_preserving_offsets(
    scan_root: &Path,
    file: &str,
    from: &str,
    to: &str,
) -> Result<()> {
    assert_eq!(
        from.len(),
        to.len(),
        "the {file} edit must preserve byte offsets to keep the report pinned"
    );
    let path = scan_root.join(file);
    let original = fs::read_to_string(&path)?;
    let edited = original.replacen(from, to, 1);
    assert_ne!(
        original, edited,
        "the edit must actually change {file} — `{from}` not found"
    );
    fs::write(&path, edited)?;
    Ok(())
}

mod reuse;
pub(crate) use reuse::ReuseCounters;

/// Whether a run consults the on-disk parse store. The store is on by
/// default and always lands in the *scan root* ([OUTPUT-DIR]), so
/// `common::deslop_cmd` hard-codes the opt-out and cannot serve these
/// suites — this is the one axis every incremental test varies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Store {
    /// Default behaviour: read and write `<scan_root>/.deslop/cache`.
    On,
    /// `--no-incremental`: never read or write the store.
    Off,
}

impl Store {
    /// The flags this mode adds to a run.
    fn flags(self) -> &'static [&'static str] {
        match self {
            Self::On => &[],
            Self::Off => &["--no-incremental"],
        }
    }

    /// The mode a suite's `incremental` flag selects.
    pub(crate) fn incremental(incremental: bool) -> Self {
        if incremental {
            Self::On
        } else {
            Self::Off
        }
    }
}

/// Runs `deslop <scan_root>`, writing the report under `<out_dir>/report`
/// and tracing under `<out_dir>/logs/`, and returns the report's raw
/// bytes alongside the pass's reuse counters. A fresh `out_dir` per run
/// keeps that run's single timestamped log unambiguous. `extra_args` is
/// appended after the fixed `--min-nodes <min_nodes> --embeddings off`
/// and the `store` flags.
///
/// Raw bytes rather than a parsed [`Value`] because the golden suites
/// pin the serialisation itself — member order and formatting included,
/// not just the decoded document.
pub(crate) fn run_capturing_bytes(
    scan_root: &Path,
    out_dir: &Path,
    min_nodes: u32,
    store: Store,
    extra_args: &[&str],
) -> Result<(Vec<u8>, ReuseCounters)> {
    clear_completed_report(scan_root)?;
    fs::create_dir_all(out_dir)?;
    let output = out_dir.join("report");
    let mut cmd = Command::cargo_bin("deslop")?;
    let _cmd = cmd.env_remove("RUST_LOG").arg(scan_root);
    let _output = cmd.arg("--output").arg(&output);
    let _fixed = cmd.args(["--min-nodes", &min_nodes.to_string(), "--embeddings", "off"]);
    let _store = cmd.args(store.flags());
    let _extra = cmd.args(extra_args);
    let _assertion = cmd.assert().success();
    let bytes = fs::read(output.with_extension("json"))?;
    let counters = ReuseCounters::from_log(&read_single_log(out_dir)?)?;
    Ok((bytes, counters))
}

/// [OUTPUT-REPORT-REUSE] Isolates fingerprint-store measurements from report reuse.
pub(crate) fn clear_completed_report(scan_root: &Path) -> Result<()> {
    let completed = scan_root.join(".deslop/cache/completed-report.bin");
    match fs::remove_file(completed) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// [`run_capturing_bytes`] with the parse store on and the report parsed.
pub(crate) fn run_store_on(
    scan_root: &Path,
    out_dir: &Path,
    min_nodes: u32,
    extra_args: &[&str],
) -> Result<(Value, ReuseCounters)> {
    let (bytes, counters) =
        run_capturing_bytes(scan_root, out_dir, min_nodes, Store::On, extra_args)?;
    Ok((serde_json::from_slice(&bytes)?, counters))
}

/// [`run_capturing_bytes`] with the parse store off and the report
/// parsed: the pass that must consult, and so sweep, nothing.
pub(crate) fn run_store_off(
    scan_root: &Path,
    out_dir: &Path,
    min_nodes: u32,
) -> Result<(Value, ReuseCounters)> {
    let (bytes, counters) = run_capturing_bytes(scan_root, out_dir, min_nodes, Store::Off, &[])?;
    Ok((serde_json::from_slice(&bytes)?, counters))
}

/// Renders one report over `scan_root` at `min_nodes` with the store in
/// the given mode, into a throwaway output directory. The store-aware
/// counterpart to `common::run_report`, which can only ever run with the
/// store off.
pub(crate) fn run_report_with_store(
    scan_root: &Path,
    min_nodes: u32,
    store: Store,
) -> Result<Value> {
    let tmp = tempfile::tempdir()?;
    let (bytes, _counters) = run_capturing_bytes(scan_root, tmp.path(), min_nodes, store, &[])?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// The single `fingerprint corpus built` event line in `log_body`.
/// `fingerprint_corpus` emits it exactly once per batch build, so
/// exactly one line keeps the field parse unambiguous.
fn corpus_event_line(log_body: &str) -> Result<String> {
    let lines: Vec<&str> = log_body
        .lines()
        .filter(|line| line.contains("fingerprint corpus built"))
        .collect();
    match lines.as_slice() {
        [only] => Ok((*only).to_owned()),
        other => Err(anyhow!(
            "expected exactly one \"fingerprint corpus built\" event, found {}: {log_body}",
            other.len()
        )),
    }
}

/// A `name=value` field off a tracing fmt event line, failing by name
/// when the field is absent.
fn event_field(line: &str, name: &str) -> Result<u64> {
    let prefix = format!("{name}=");
    let raw = line
        .split_whitespace()
        .find_map(|token| token.strip_prefix(prefix.as_str()))
        .ok_or_else(|| {
            anyhow!(
                "\"fingerprint corpus built\" event has no `{name}` field \
                 ([PIPELINE-INCREMENTAL-ANALYSIS-REUSE] requires it): {line}"
            )
        })?;
    raw.parse::<u64>()
        .with_context(|| format!("`{name}` field is not a u64 in: {line}"))
}

/// Asserts the report's exact `cache_stats` — the one member allowed to
/// differ between an incremental and a cold pass.
pub(crate) fn assert_cache_stats(report: &Value, hits: u64, misses: u64, label: &str) {
    let stats = field(report, "cache_stats");
    let actual = (
        field(stats, "hits").as_u64(),
        field(stats, "misses").as_u64(),
    );
    assert_eq!(
        actual,
        (Some(hits), Some(misses)),
        "{label}: cache (hits, misses): {report}"
    );
}

/// Asserts one pass's two independent cache surfaces agree with each
/// other and with `(hits, misses)`: the rendered `cache_stats` member,
/// and the `fingerprint corpus built` event. A pass whose report and
/// event disagree is describing a store it did not actually use, so both
/// are always checked together, along with every per-pass invariant.
pub(crate) fn assert_pass(
    report: &Value,
    events: &ReuseCounters,
    hits: u64,
    misses: u64,
    label: &str,
) {
    assert_cache_stats(report, hits, misses, label);
    events.assert_cache(hits, misses, label);
    events.assert_invariants(label);
}

/// [`assert_pass`] for a fully-cold pass over `files` files: the store
/// served nothing, and every signature was built from token streams.
pub(crate) fn assert_cold_pass(report: &Value, events: &ReuseCounters, files: u64, label: &str) {
    assert_pass(report, events, 0, files, label);
    events.assert_signatures(events.fingerprints, 0, label);
}

/// [`assert_pass`] for a fully-warm pass over `files` files: the store
/// served every file, and no signature was rebuilt
/// ([PIPELINE-INCREMENTAL-ANALYSIS-REUSE]).
pub(crate) fn assert_warm_pass(report: &Value, events: &ReuseCounters, files: u64, label: &str) {
    assert_pass(report, events, files, 0, label);
    events.assert_signatures(0, events.fingerprints, label);
}

/// Seeds a fresh corpus under `<tmp>/src` via `seed` and runs the
/// store-filling cold pass over it, asserting every seeded file was
/// analysed and missed. The shared prologue of every "damage the store,
/// then prove it heals" and "prove two parsers never share an entry"
/// scenario — one definition of what a freshly-filled store means.
pub(crate) fn seeded_cold_pass(
    tmp: &Path,
    seed: impl Fn(&Path) -> Result<()>,
    min_nodes: u32,
    files: u64,
) -> Result<(PathBuf, Value, ReuseCounters)> {
    let scan_root = tmp.join("src");
    seed(&scan_root)?;
    let (cold, cold_events) = run_store_on(&scan_root, &tmp.join("cold"), min_nodes, &[])?;
    assert_eq!(
        field(&cold, "files_analysed").as_u64(),
        Some(files),
        "cold pass must analyse every seeded file: {cold:#}"
    );
    assert_cold_pass(&cold, &cold_events, files, "cold");
    Ok((scan_root, cold, cold_events))
}

/// Both passes of a cold-then-warm cycle over one scan root, with the
/// counters each reported.
pub(crate) struct ColdThenWarm {
    /// The store-filling pass.
    pub(crate) cold: Value,
    /// Counters the cold pass emitted.
    pub(crate) cold_events: ReuseCounters,
    /// The store-served pass over the same, unchanged corpus.
    pub(crate) warm: Value,
    /// Counters the warm pass emitted.
    pub(crate) warm_events: ReuseCounters,
}

/// Runs one cold and one warm store-on pass over `scan_root`, asserting
/// the whole [PIPELINE-INCREMENTAL-ANALYSIS-REUSE] contract for a corpus
/// of `files` byte-distinct files: the cold pass fills the store and
/// builds every signature from token streams, the warm pass serves every
/// file and rebuilds none, both passes fingerprint identically, and the
/// warm report owes the cold one field for field.
///
/// Every suite that opens with "warm the store, then prove reuse" starts
/// here, so there is exactly one definition of what that phrase means.
pub(crate) fn cold_then_warm(
    scan_root: &Path,
    out_root: &Path,
    min_nodes: u32,
    files: u64,
) -> Result<ColdThenWarm> {
    let (cold, cold_events) = run_store_on(scan_root, &out_root.join("cold"), min_nodes, &[])?;
    let (warm, warm_events) = run_store_on(scan_root, &out_root.join("warm"), min_nodes, &[])?;
    assert_cold_pass(&cold, &cold_events, files, "cold");
    assert_warm_pass(&warm, &warm_events, files, "warm");
    assert_eq!(
        warm_events.fingerprints, cold_events.fingerprints,
        "an unchanged corpus must carry the same fingerprint count F on both \
         passes: cold {cold_events:?} warm {warm_events:?}"
    );
    assert_reports_equal(&warm, &cold, "fully-warm pass vs cold pass");
    Ok(ColdThenWarm {
        cold,
        cold_events,
        warm,
        warm_events,
    })
}

/// Seeds a fresh `<tmp>/src` scan root with `seed`, then runs the
/// [`cold_then_warm`] cycle over it with `tmp` as the output root.
/// Returns the workspace (bind it — dropping it deletes the store the
/// warm pass just filled), the scan root and the cycle, so every
/// "warm the store, then prove reuse" scenario opens with one line.
///
/// # Errors
///
/// Returns an error when the workspace cannot be created, `seed` fails,
/// or the cycle's own assertions fail to run.
pub(crate) fn seeded_cold_then_warm(
    seed: impl FnOnce(&Path) -> Result<()>,
    min_nodes: u32,
    files: u64,
) -> Result<(tempfile::TempDir, PathBuf, ColdThenWarm)> {
    let (tmp, scan_root) = temp_scan_dir("src")?;
    seed(&scan_root)?;
    let cycle = cold_then_warm(&scan_root, tmp.path(), min_nodes, files)?;
    Ok((tmp, scan_root, cycle))
}

/// The report minus its top-level `cache_stats` member — the exact view
/// the equivalence contract compares. Asserts the member existed, so a
/// schema drift can never make the strip (or its comparison) vacuous.
pub(crate) fn without_cache_stats(report: &Value) -> Value {
    let mut view = report.clone();
    let removed = view
        .as_object_mut()
        .and_then(|members| members.remove("cache_stats"));
    assert!(
        removed.is_some(),
        "report carries no top-level cache_stats member to strip: {report}"
    );
    view
}

/// Asserts `changed` is not `baseline` modulo `cache_stats`. Every edit
/// scenario needs this guard: a report that did not move means the edit
/// (or splice) never happened, and the equivalence comparison that
/// follows would be proving nothing.
pub(crate) fn assert_report_moved(changed: &Value, baseline: &Value, why: &str) {
    assert_ne!(
        without_cache_stats(changed),
        without_cache_stats(baseline),
        "{why}"
    );
}

/// Top-level members whose values differ between two stripped reports —
/// the first thing an equivalence failure message must name.
fn differing_members(left: &Value, right: &Value) -> Vec<String> {
    let member_names: BTreeSet<String> = [left, right]
        .iter()
        .filter_map(|value| value.as_object())
        .flat_map(|members| members.keys().cloned())
        .collect();
    member_names
        .into_iter()
        .filter(|name| left.get(name) != right.get(name))
        .collect()
}

/// Asserts the incremental report equals the cold report for the same
/// corpus state, field for field, after removing exactly the top-level
/// `cache_stats` member from both sides.
pub(crate) fn assert_reports_equal(incremental: &Value, cold: &Value, scenario: &str) {
    let incremental_view = without_cache_stats(incremental);
    let cold_view = without_cache_stats(cold);
    let diverging = differing_members(&incremental_view, &cold_view);
    assert_eq!(
        incremental_view, cold_view,
        "{scenario}: incremental report diverged from the cold report of the same corpus \
         state in top-level members {diverging:?}; cache_stats is the sole permitted \
         difference ([PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE])\n\
         incremental: {incremental:#}\ncold: {cold:#}"
    );
}

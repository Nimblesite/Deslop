//! The deterministic mock-embedder entry point shared by every
//! embedding suite ([FUSED-EMBED-PROVIDER]).
//!
//! Imported explicitly with `use crate::common::embeddings::*;`, for the
//! same reason as `signals`: a glob re-export would be an unused import
//! in every binary that never wires an embedder.

use std::path::Path;

use anyhow::anyhow;
use serde_json::Value;

use super::{deslop_cmd, field, fixture, load_json, seed, with_ext, Result};
use crate::mock_ollama::MockOllama;

/// The `embedding_provenance` block of the report a run wrote under
/// `tmp`, erroring when it is absent so a missing block can never pass
/// for a zero counter.
pub(crate) fn embedding_provenance(tmp: &Path) -> Result<Value> {
    let report = load_json(&with_ext(&tmp.join("report"), "json"))?;
    report
        .get("embedding_provenance")
        .cloned()
        .ok_or_else(|| anyhow!("embedding_provenance missing: {report}"))
}

/// One `u64` counter of a provenance block, or `0` when absent.
pub(crate) fn provenance_metric(provenance: &Value, field: &str) -> u64 {
    provenance
        .get(field)
        .and_then(Value::as_u64)
        .unwrap_or_default()
}

/// Runs a scan with the deterministic mock embedder wired in and
/// returns the parsed report ([FUSED-EMBED-PROVIDER]).
///
/// Every embedding suite reaches the pipeline through the same four
/// flags — the provider, model and `--embeddings required` mode are
/// fixed by the mock, and only the scan root, output prefix, `min_nodes`
/// and endpoint vary. Restating that argument list per suite is how a
/// flag rename would silently reach only some of them.
/// Seeds `corpus` into a fresh workspace and scans it with `server`'s
/// deterministic embeddings at `min_nodes`, returning the workspace
/// (bind it — dropping it deletes the tree the report names) and the
/// parsed report.
pub(crate) fn mock_embedding_run(
    server: &MockOllama,
    corpus: &str,
    min_nodes: &str,
) -> Result<(tempfile::TempDir, Value)> {
    let workspace = tempfile::tempdir()?;
    seed(&fixture(corpus), workspace.path())?;
    let output = workspace.path().join("report");
    let report =
        run_mock_embedding_report(workspace.path(), &output, min_nodes, server.endpoint())?;
    Ok((workspace, report))
}

pub(crate) fn run_mock_embedding_report(
    scan_root: &Path,
    output: &Path,
    min_nodes: &str,
    endpoint: &str,
) -> Result<Value> {
    let mut command = deslop_cmd(scan_root, output)?;
    let _assertion = command
        .args([
            "--min-nodes",
            min_nodes,
            "--embeddings",
            "required",
            "--embedding-provider",
            "ollama",
            "--embedding-model",
            "nomic-embed-text",
            "--embedding-endpoint",
            endpoint,
        ])
        .assert()
        .success();
    load_json(&output.with_extension("json"))
}

/// Seeds a private copy of `fixture_root` under a throwaway temp dir and
/// scans that copy with the mock embedder ([FUSED-EMBED-PROVIDER]).
///
/// `--embeddings required` writes `.deslop/cache/embeddings/` into the
/// *scan root* ([OUTPUT-DIR]), so scanning a copy is what keeps the
/// committed fixture pristine. Every GH #119 suite needs exactly this
/// preamble, and a per-suite copy of it is duplication this repo's own
/// gate counts against it.
pub(crate) fn scan_fixture_copy_with_mock(
    fixture_root: &Path,
    min_nodes: &str,
    endpoint: &str,
) -> Result<Value> {
    let tmp = tempfile::tempdir()?;
    let output = tmp.path().join("report");
    let scan_root = tmp.path().join("src");
    seed(fixture_root, &scan_root)?;
    run_mock_embedding_report(&scan_root, &output, min_nodes, endpoint)
}

/// Scans a copy of just the LSH-plus-embedding ledger pair from
/// `ts-mixed-band` with the mock embedder at `endpoint` wired in, so the
/// pair carries no structural anchor and no byte proof.
pub(crate) fn run_ledger_pair_report(endpoint: &str, scan_root: &Path) -> Result<Value> {
    let fixtures = fixture("ts-mixed-band");
    for name in ["ledger_a.ts", "ledger_c.ts"] {
        let _bytes = std::fs::copy(fixtures.join(name), scan_root.join(name))?;
    }
    run_mock_embedding_report(scan_root, &scan_root.join("report"), "12", endpoint)
}

/// Files [`run_ledger_pair_report`] seeds; a report that read both names this many.
const LEDGER_PAIR_FILES: u64 = 2;

/// [`run_ledger_pair_report`] against `server` in a throwaway directory, asserted
/// to have read both ledgers. The directory comes back because callers read
/// occurrence bytes from it.
pub(crate) fn ledger_pair_run(server: &MockOllama) -> Result<(tempfile::TempDir, Value)> {
    let workspace = tempfile::tempdir()?;
    let report = run_ledger_pair_report(server.endpoint(), workspace.path())?;
    assert_eq!(
        field(&report, "files_analysed").as_u64(),
        Some(LEDGER_PAIR_FILES),
        "both seeded ledgers must be read"
    );
    Ok((workspace, report))
}

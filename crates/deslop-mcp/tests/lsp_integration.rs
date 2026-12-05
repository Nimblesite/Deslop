//! End-to-end test for the LSP+MCP side-by-side architecture
//! ([MCP-WHY-LIVE], [MCP-IPC-CLIENT]).
//!
//! Spawns the real `deslop-lsp` binary, waits for its IPC socket at
//! `.deslop/cache/deslop.sock`, then spawns `deslop-mcp` against the
//! same workspace and calls `find-similar` over the MCP wire. The
//! call traverses MCP → IPC socket → LSP → live analysis → IPC reply
//! → MCP response — the same chain agents will hit in production.
//!
//! Without this test the MCP `find-similar` path is only exercised in
//! the `LspNotRunning` error case, leaving every success branch in
//! `tools/handlers.rs` uncovered.

#![cfg(unix)]

use std::{
    fs,
    os::unix::{fs::symlink, net::SocketAddr},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{anyhow, ensure, Result};
use common::{
    array_field, assert_production_embedding_models, call_tool, copied_fixture, error_and_message,
    fixture_with_lsp, initialized_mcp, live_mcp_after_state_file,
    lsp_child::{lsp_workspace_with_socket, wait_for_path},
    overwrite_beta_with_unique_class, request_duplicates_summary, spawn_lsp_and_wait_for_socket,
    structured_content, u64_field, wait_for_state_then_init_mcp, ChildKillOnDrop, McpHandle,
    MODELS_FIELD, NAME_FIELD, SOCKET_TIMEOUT,
};
use deslop_test_support::find_similar_fixture::{
    COPY_OF_SETTLE, LEDGER_FILE as LEDGER, LEDGER_SOURCE,
};
use deslop_test_support::workspace_bin;
use serde_json::{json, Value};

use crate::common;

const TOOLS_CALL_METHOD: &str = "tools/call";
const ARGUMENTS_FIELD: &str = "arguments";
const RESCAN_TOOL: &str = "rescan";
const REPORT_GET_TOOL: &str = "duplicates";
const SESSION_TOOL: &str = "session";
const ACTION_FIELD: &str = "action";
const FIND_SIMILAR_TOOL: &str = "find-similar";
/// Places a snippet's code already occupies outside any returned cluster
/// ([MCP-TOOL-FINDSIMILAR-EXISTING]).
const EXISTING_FIELD: &str = "existing";
/// Rows of the `Ledger` class — the outermost match for the snippet below.
const LEDGER_CLASS_ROWS: (u64, u64) = (3, 21);
/// The page a rescan asks for when it must return every surviving cluster.
const RESCAN_PAGE_LIMIT: u64 = 100;
/// The page a rescan asks for when only the generation matters.
const ONE_CLUSTER_PAGE: u64 = 1;

/// Rescans `paths` with a page of `limit` clusters and returns the raw
/// response, so a failure message can still show it.
fn rescan_paths(mcp: &mut McpHandle, paths: &[PathBuf], limit: u64) -> Result<Value> {
    mcp.request(
        TOOLS_CALL_METHOD,
        &json!({
            (NAME_FIELD): RESCAN_TOOL,
            (ARGUMENTS_FIELD): { "paths": paths, "limit": limit }
        }),
    )
}

/// [MCP-IPC-CLIENT] When the LSP is running, MCP must delegate
/// `find-similar` to the LSP IPC socket and return real cluster data
/// — never `LspNotRunning`. This is the success path that lives
/// behind the IPC chain in production.
#[test]
fn find_similar_via_mcp_delegates_to_running_lsp() -> Result<()> {
    let (workspace, _lsp_guard, _socket) = lsp_workspace_with_socket()?;
    let mut mcp = wait_for_state_then_init_mcp(workspace.path())?;

    let response = mcp.request(
        TOOLS_CALL_METHOD,
        &json!({
            (NAME_FIELD): FIND_SIMILAR_TOOL,
            (ARGUMENTS_FIELD): {
                "snippet": include_str!("fixtures/csharp-mcp/Alpha.cs"),
                "language": "csharp",
                "top_n": 5
            }
        }),
    )?;

    let structured = structured_content(&response, FIND_SIMILAR_TOOL)?;
    let clusters = array_field(&structured, "clusters")?;
    ensure!(
        !clusters.is_empty(),
        "find-similar must return live LSP clusters: {response}"
    );
    ensure!(
        structured.get("below_min_nodes") == Some(&Value::Bool(false)),
        "fixture snippet must be large enough to fingerprint: {response}"
    );
    // [MCP-TOOL-FINDSIMILAR-EXISTING] Every place the snippet matches is
    // already listed by a returned cluster, so nothing is repeated.
    ensure!(
        array_field(&structured, EXISTING_FIELD)?.is_empty(),
        "a clustered snippet's places are answered by the cluster alone: {response}"
    );
    Ok(())
}

/// [MCP-TOOL-FINDSIMILAR-EXISTING] #309 — a verbatim copy of code that
/// exists once is in no cluster, and used to come back empty: the answer
/// an agent reads as "nothing like this exists". Over MCP → IPC → LSP the
/// snippet answer names the one place the code already lives.
#[test]
fn find_similar_reports_the_only_existing_copy_of_code_found_once() -> Result<()> {
    let workspace = copied_fixture()?;
    fs::write(workspace.path().join(LEDGER), LEDGER_SOURCE)?;
    let _lsp_guard = spawn_lsp_and_wait_for_socket(workspace.path())?;
    let mut mcp = wait_for_state_then_init_mcp(workspace.path())?;
    let response = mcp.request(
        TOOLS_CALL_METHOD,
        &json!({
            (NAME_FIELD): FIND_SIMILAR_TOOL,
            (ARGUMENTS_FIELD): { "snippet": COPY_OF_SETTLE, "language": "csharp" }
        }),
    )?;
    let structured = structured_content(&response, FIND_SIMILAR_TOOL)?;
    ensure!(
        structured.get("below_min_nodes") == Some(&Value::Bool(false)),
        "the copy is large enough to fingerprint: {response}"
    );
    ensure!(
        array_field(&structured, "clusters")?.is_empty(),
        "the ledger is duplicated nowhere, so no cluster answers: {response}"
    );
    let existing = array_field(&structured, EXISTING_FIELD)?;
    let [found] = existing.as_slice() else {
        return Err(anyhow!(
            "exactly one existing place, outermost only: {response}"
        ));
    };
    ensure!(
        found.get("path").and_then(Value::as_str) == Some(LEDGER),
        "the match names the ledger: {response}"
    );
    ensure!(
        (
            u64_field(found, "start_line")?,
            u64_field(found, "end_line")?
        ) == LEDGER_CLASS_ROWS,
        "the match spans the ledger class: {response}"
    );
    ensure!(
        found.get("hidden") == Some(&Value::Bool(false)),
        "an ordinary source file is not hidden: {response}"
    );
    Ok(())
}

/// [MCP-IPC-CLIENT] [REMOVE-STUB] `list-embedding-models` is another
/// compute tool: MCP must delegate it to the live LSP IPC socket. With
/// the stub provider removed from production payloads, the live LSP
/// returns whatever Ollama reports — empty when Ollama is unreachable.
/// CI never has Ollama running, so the wire payload must be an empty
/// array (no stub fallback row, no legacy keys).
#[test]
fn list_embedding_models_via_mcp_delegates_to_running_lsp() -> Result<()> {
    let (workspace, _lsp_guard, _socket) = lsp_workspace_with_socket()?;

    let mut mcp = initialized_mcp(workspace.path())?;
    let response = mcp.request(
        TOOLS_CALL_METHOD,
        &json!({ (NAME_FIELD): SESSION_TOOL, (ARGUMENTS_FIELD): { (ACTION_FIELD): "list-embedding-models" } }),
    )?;
    let structured = structured_content(&response, SESSION_TOOL)?;
    assert_production_embedding_models(array_field(&structured, MODELS_FIELD)?)?;
    Ok(())
}

/// [MCP-IPC-CLIENT] Issue #286: `set-embedding-model` must travel the
/// same IPC chain as every other compute tool. It used to ignore its
/// arguments and answer `LspNotRunning` unconditionally — on every
/// platform, while the LSP was up and serving `find-similar` from this
/// very socket — so the tool could never succeed and its error blamed a
/// server that was running.
///
/// An unregistered provider id keeps the assertion independent of
/// whether an Ollama daemon happens to be installed: the only component
/// that can name the registered providers is the live LSP's registry,
/// so an error naming the request proves the argument crossed the IPC
/// boundary rather than being discarded by the MCP backend.
#[test]
fn issue_286_set_embedding_model_reaches_the_running_lsp() -> Result<()> {
    let (workspace, _lsp_guard, _socket) = lsp_workspace_with_socket()?;
    let mut mcp = wait_for_state_then_init_mcp(workspace.path())?;

    let response = mcp.request(
        TOOLS_CALL_METHOD,
        &json!({
            (NAME_FIELD): SESSION_TOOL,
            (ARGUMENTS_FIELD): {
                (ACTION_FIELD): "set-embedding-model",
                "user_initiated": true,
                "provider_id": "definitely-not-a-registered-provider",
                "model_id": "nomic-embed-text"
            }
        }),
    )?;

    let rendered = response.to_string();
    ensure!(
        !rendered.contains("LSP is not running"),
        "issue #286: set-embedding-model reported the LSP as down while the LSP was serving this very socket: {response}"
    );
    ensure!(
        !rendered.contains("method-not-found"),
        "issue #286: the LSP IPC table must route embedding/setModel: {response}"
    );
    ensure!(
        rendered.contains("definitely-not-a-registered-provider"),
        "issue #286: the live provider registry must reject the requested provider by name, proving the argument reached the LSP: {response}"
    );
    Ok(())
}

/// [MCP-IPC-CLIENT] Agent `rescan` must ask the running LSP to execute
/// `deslop.lsp.refreshReport`, then return top offenders from the
/// refreshed state file.
#[test]
fn rescan_via_mcp_triggers_lsp_reanalysis() -> Result<()> {
    // [MCP-IPC-CLIENT] / [LIVE-IPC-SOCKET] rescan triggers a full LSP
    // re-analysis over IPC. The MCP response reflects the new state
    // immediately — without round-tripping through `live-report.json`,
    // which is now an LSP-private warm-start cache only ([LIVE-SEED-CACHE]).
    let (workspace, _lsp_guard) = fixture_with_lsp()?;

    let mut mcp = initialized_mcp(workspace.path())?;
    // Flush any pending cold-pass install so the post-mutation rescan
    // does not race a delayed background commit.
    let _flush = mcp.request(
        TOOLS_CALL_METHOD,
        &json!({ (NAME_FIELD): RESCAN_TOOL, (ARGUMENTS_FIELD): { "limit": 1 } }),
    )?;
    let before = mcp.request(
        TOOLS_CALL_METHOD,
        &json!({ (NAME_FIELD): "duplicates", (ARGUMENTS_FIELD): { "offset": 0, "limit": 100, "detail": "full" } }),
    )?;
    let before_structured = structured_content(&before, "duplicates")?;
    let before_count = before_structured
        .get("total_clusters")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let stale_cluster_id = beta_cluster_id(&before, &before_structured)?;
    ensure!(
        before_count > 0,
        "fixture must start with at least one cluster: {before}"
    );

    let beta = overwrite_beta_with_unique_class(workspace.path())?;
    let response = rescan_paths(&mut mcp, std::slice::from_ref(&beta), RESCAN_PAGE_LIMIT)?;
    let after = structured_content(&response, RESCAN_TOOL)?;
    let after_count = after
        .pointer("/page/total_clusters")
        .and_then(Value::as_u64)
        .unwrap_or(before_count);
    ensure!(
        after_count < before_count,
        "rescan must trigger LSP re-analysis and drop the edited Beta.cs clone: {before_count} -> {after_count}; response {response}"
    );
    assert_rescan_progress(&after, &response)?;
    let clusters = rescan_clusters(&after, &response)?;
    ensure!(
        clusters.len() as u64 == after_count,
        "with n=100, rescan clusters must match total_clusters: {response}"
    );
    assert_stale_cluster_absent(clusters, &stale_cluster_id, &response)?;

    // Cross-check: a follow-up plain `report-get` over IPC sees the
    // same fresh state — proving the read path doesn't leak the
    // pre-edit cluster from any cache.
    let cross = mcp.request(
        TOOLS_CALL_METHOD,
        &json!({ (NAME_FIELD): REPORT_GET_TOOL, (ARGUMENTS_FIELD): { "offset": 0, "limit": 100 } }),
    )?;
    let cross_structured = structured_content(&cross, REPORT_GET_TOOL)?;
    let cross_count = cross_structured
        .get("total_clusters")
        .and_then(Value::as_u64)
        .unwrap_or(before_count);
    ensure!(
        cross_count == after_count,
        "MCP report-get after rescan must match the rescan response: rescan={after_count}, report-get={cross_count}"
    );
    Ok(())
}

#[test]
fn issue_135_rescan_generation_matches_report_get_and_session_config() -> Result<()> {
    let (workspace, _lsp_guard, mut mcp) = live_mcp_after_state_file()?;
    let beta = overwrite_beta_with_unique_class(workspace.path())?;
    let response = rescan_paths(&mut mcp, std::slice::from_ref(&beta), ONE_CLUSTER_PAGE)?;
    let after = structured_content(&response, RESCAN_TOOL)?;
    assert_rescan_generation_matches_visible_state(&mut mcp, &after)?;
    Ok(())
}

fn beta_cluster_id(response: &Value, structured: &Value) -> Result<String> {
    structured
        .get("clusters")
        .and_then(Value::as_array)
        .and_then(|clusters| {
            clusters
                .iter()
                .find(|cluster| cluster_touches_beta(cluster))
        })
        .and_then(|cluster| cluster.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("fixture must report a Beta.cs cluster before edit: {response}"))
}

fn assert_rescan_progress(after: &Value, response: &Value) -> Result<()> {
    let summary = after
        .get("summary")
        .ok_or_else(|| anyhow!("rescan must expose refresh progress summary: {response}"))?;
    ensure!(
        summary
            .get("clusters_removed")
            .and_then(Value::as_u64)
            .is_some_and(|removed| removed >= 1),
        "rescan summary must show removed stale clusters: {response}"
    );
    ensure!(
        after.get("generation").and_then(Value::as_u64).is_some(),
        "rescan must expose the refreshed generation: {response}"
    );
    ensure!(
        after.pointer("/page/page/limit").and_then(Value::as_u64) == Some(100),
        "rescan must echo the requested page limit: {response}"
    );
    Ok(())
}

fn assert_rescan_generation_matches_visible_state(
    mcp: &mut McpHandle,
    after: &Value,
) -> Result<()> {
    let rescan_generation = u64_field(after, "generation")?;
    let report_page = call_tool(mcp, REPORT_GET_TOOL, &json!({ "offset": 0, "limit": 0 }))?;
    let session_config = call_tool(mcp, SESSION_TOOL, &json!({}))?;
    ensure!(
        report_page.get("generation").and_then(Value::as_u64) == Some(rescan_generation),
        "issue #135: rescan generation must match report-get generation: rescan {rescan_generation}, report {report_page}"
    );
    ensure!(
        session_config.get("generation").and_then(Value::as_u64) == Some(rescan_generation),
        "issue #135: rescan generation must match session-config generation: rescan {rescan_generation}, session {session_config}"
    );
    Ok(())
}

fn rescan_clusters<'a>(after: &'a Value, response: &Value) -> Result<&'a [Value]> {
    after
        .pointer("/page/clusters")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| anyhow!("rescan clusters must be an array: {response}"))
}

fn assert_stale_cluster_absent(
    clusters: &[Value],
    stale_cluster_id: &str,
    response: &Value,
) -> Result<()> {
    ensure!(
        clusters.iter().all(|cluster| {
            cluster.get("id").and_then(Value::as_str) != Some(stale_cluster_id)
        }),
        "rescan(paths) must not return the stale edited-path cluster id {stale_cluster_id}: {response}"
    );
    Ok(())
}

fn cluster_touches_beta(cluster: &Value) -> bool {
    cluster
        .get("occurrences")
        .and_then(Value::as_array)
        .is_some_and(|occurrences| {
            occurrences.iter().any(|occurrence| {
                occurrence
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|path| path.ends_with("Beta.cs"))
            })
        })
}

/// [MCP-IPC-CLIENT] / #642: without a running `deslop-lsp`, `duplicates`
/// returns `LSP is not running` (-32004). Starting `deslop-lsp <root>`
/// headless with stdin held open (no editor `initialize` handshake) binds the
/// IPC socket so the same `deslop-mcp` answers `duplicates` with real clusters.
#[test]
fn headless_lsp_with_open_stdin_serves_mcp_without_editor_handshake() -> Result<()> {
    let workspace = copied_fixture()?;
    let mut mcp = initialized_mcp(workspace.path())?;
    let offline = request_duplicates_summary(&mut mcp, RESCAN_PAGE_LIMIT)?;
    let (error, message) = error_and_message(&offline)?;
    ensure!(
        error.get("code").and_then(Value::as_i64) == Some(-32_004),
        "expected -32004 without deslop-lsp: {offline}"
    );
    ensure!(
        message.contains("LSP is not running"),
        "expected LSP-not-running message: {message}"
    );
    let headless_lsp = Command::new(workspace_bin("deslop-lsp"))
        .arg(workspace.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let _guard = ChildKillOnDrop(headless_lsp);
    let endpoint = deslop_core::live::transport::endpoint_path(workspace.path());
    wait_for_path(&endpoint, SOCKET_TIMEOUT)?;
    let live = request_duplicates_summary(&mut mcp, RESCAN_PAGE_LIMIT)?;
    let payload = structured_content(&live, REPORT_GET_TOOL)?;
    let total = u64_field(&payload, "total_clusters")?;
    ensure!(
        total > 0,
        "headless deslop-lsp must serve real clusters to deslop-mcp: {live}"
    );
    Ok(())
}

/// Long subdirectory segment that pushes the canonical socket path past both
/// macOS (104-byte) and Linux (108-byte) `sun_path` limits.
const LONG_DIR_SEGMENT: &str =
    "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz";
/// Short symlink leaf inside `/tmp` so the raw alias fits `sun_path`.
const SHORT_ALIAS_LEAF: &str = "w";

/// Returns the ordered cluster IDs from a `duplicates` summary call.
fn duplicate_ids(mcp: &mut McpHandle) -> Result<Vec<String>> {
    let response = request_duplicates_summary(mcp, RESCAN_PAGE_LIMIT)?;
    let payload = structured_content(&response, REPORT_GET_TOOL)?;
    let clusters = array_field(&payload, "clusters")?;
    let ids: Vec<String> = clusters
        .iter()
        .filter_map(|cluster| cluster.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    ensure!(!ids.is_empty(), "expected at least one cluster: {response}");
    Ok(ids)
}

/// Copies the top-level files from `src` into `dst`.
fn copy_flat_dir(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let _bytes = fs::copy(entry.path(), dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// [LIVE-IPC-SOCKET] / #630: when a workspace is opened via a short symlink
/// alias whose raw socket path fits `sun_path` while its canonical path
/// exceeds `sun_path`, both `deslop-lsp` and `deslop-mcp` must agree on the
/// transport and return the exact same cluster IDs as the canonical spelling.
#[test]
fn symlink_alias_straddling_unix_socket_limit_connects_mcp_to_lsp() -> Result<()> {
    let fixture = copied_fixture()?;
    let long_root = fixture.path().join(LONG_DIR_SEGMENT);
    copy_flat_dir(fixture.path(), &long_root)?;
    let canonical_root = fs::canonicalize(&long_root)?;
    let alias_dir = tempfile::Builder::new().prefix("d").tempdir_in("/tmp")?;
    let alias_root = alias_dir.path().join(SHORT_ALIAS_LEAF);
    symlink(&canonical_root, &alias_root)?;
    ensure!(
        SocketAddr::from_pathname(alias_root.join(".deslop/cache/deslop.sock")).is_ok(),
        "raw alias socket path must fit sun_path: {}",
        alias_root.display()
    );
    ensure!(
        SocketAddr::from_pathname(canonical_root.join(".deslop/cache/deslop.sock")).is_err(),
        "canonical socket path must exceed sun_path: {}",
        canonical_root.display()
    );
    let alias_ids = {
        let _lsp = spawn_lsp_and_wait_for_socket(&alias_root)?;
        let mut mcp = initialized_mcp(&alias_root)?;
        duplicate_ids(&mut mcp)?
    };
    let canonical_ids = {
        let _lsp = spawn_lsp_and_wait_for_socket(&canonical_root)?;
        let mut mcp = initialized_mcp(&canonical_root)?;
        duplicate_ids(&mut mcp)?
    };
    ensure!(
        alias_ids == canonical_ids,
        "alias ids {alias_ids:?} must match canonical ids {canonical_ids:?}"
    );
    Ok(())
}

//! End-to-end tests for headless `deslop-lsp` startup and Unix symlink
//! aliases straddling the platform `sun_path` limit ([MCP-IPC-CLIENT],
//! [LIVE-IPC-SOCKET]).

#![cfg(unix)]

use std::{
    fs,
    os::unix::{fs::symlink, net::SocketAddr},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{ensure, Result};
use common::{
    array_field, copied_fixture, error_and_message, initialized_mcp, lsp_child::wait_for_path,
    request_duplicates_summary, spawn_lsp_and_wait_for_socket, structured_content, u64_field,
    ChildKillOnDrop, McpHandle, LIVE_REPORT_STATE_FILE, SOCKET_TIMEOUT,
};
use deslop_test_support::workspace_bin;
use serde_json::Value;

use crate::common;

/// Tool name for the paginated duplicate report query.
const REPORT_GET_TOOL: &str = "duplicates";
/// Page limit large enough to return every fixture cluster.
const PAGE_LIMIT: u64 = 100;
/// Long subdirectory segment that pushes the canonical socket path past both
/// macOS (104-byte) and Linux (108-byte) `sun_path` limits.
const LONG_DIR_SEGMENT: &str =
    "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz";
/// Short symlink leaf inside `/tmp` so the raw alias fits `sun_path`.
const SHORT_ALIAS_LEAF: &str = "w";

/// Returns the ordered cluster IDs from a `duplicates` summary call.
fn duplicate_ids(mcp: &mut McpHandle) -> Result<Vec<String>> {
    let response = request_duplicates_summary(mcp, PAGE_LIMIT)?;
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

/// [MCP-IPC-CLIENT] / #642: without a running `deslop-lsp`, `duplicates`
/// returns `LSP is not running` (-32004). Starting `deslop-lsp <root>`
/// headless with stdin held open (no editor `initialize` handshake) binds the
/// IPC socket so the same `deslop-mcp` answers `duplicates` with real clusters.
#[test]
fn headless_lsp_with_open_stdin_serves_mcp_without_editor_handshake() -> Result<()> {
    let workspace = copied_fixture()?;
    let mut mcp = initialized_mcp(workspace.path())?;
    let offline = request_duplicates_summary(&mut mcp, PAGE_LIMIT)?;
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
    wait_for_path(
        &workspace.path().join(LIVE_REPORT_STATE_FILE),
        SOCKET_TIMEOUT,
    )?;
    let live = request_duplicates_summary(&mut mcp, PAGE_LIMIT)?;
    let payload = structured_content(&live, REPORT_GET_TOOL)?;
    let total = u64_field(&payload, "total_clusters")?;
    ensure!(
        total > 0,
        "headless deslop-lsp must serve real clusters to deslop-mcp: {live}"
    );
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

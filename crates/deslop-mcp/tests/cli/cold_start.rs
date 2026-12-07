//! [LIVE-COLD-START] Real editor and MCP clients during the first scan.
#![cfg(unix)]

use std::{
    fs::{self, File},
    io::BufReader,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc,
    thread,
};

use anyhow::{ensure, Context, Result};
use deslop_test_support::spawn_deslop_lsp;
use serde_json::json;

use crate::common::{
    call_tool, copied_fixture, error_and_message, initialized_mcp,
    lsp_child::{lsp_handshake, wait_for_analysis_state},
    request_duplicates_summary, ChildKillOnDrop, McpHandle, SOCKET_TIMEOUT,
};

/// Number of clusters requested from each MCP query.
const PAGE_LIMIT: u64 = 10;
/// JSON-RPC code for an active first scan.
const ANALYSIS_PENDING: i64 = -32_005;
/// Stable MCP backend error code for a failed scan or absent server.
const BACKEND_ERROR: i64 = -32_004;
/// MCP name for the published cluster page.
const DUPLICATES: &str = "duplicates";

/// Runs one blocking wire or file operation with a failure deadline. The
/// timeout never decides the phase of the scan; the FIFO controls the scan.
fn background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> mpsc::Receiver<Result<T>> {
    let (sender, receiver) = mpsc::channel();
    let _worker = thread::spawn(move || {
        let _delivered = sender.send(work());
    });
    receiver
}

/// Spawn with the process guard already owned before the handshake, so a
/// regression that blocks initialization cannot strand a child on timeout.
fn editor_connection(
    root: &Path,
    expected_states: &'static [&'static str],
) -> Result<(ChildKillOnDrop, mpsc::Receiver<Result<()>>)> {
    let mut lsp = ChildKillOnDrop(spawn_deslop_lsp(root, Stdio::null())?);
    let mut input = lsp.0.stdin.take().context("editor input")?;
    let mut output = BufReader::new(lsp.0.stdout.take().context("editor output")?);
    let (sender, ready) = mpsc::channel();
    let _editor = thread::spawn(move || {
        if let Err(error) = lsp_handshake(&mut input, &mut output) {
            let _sent = sender.send(Err(error));
            return;
        }
        for &state in expected_states {
            let event = wait_for_analysis_state(&mut output, state);
            if sender.send(event).is_err() {
                return;
            }
        }
        let _drained = std::io::copy(&mut output, &mut std::io::sink());
        drop(input);
    });
    Ok((lsp, ready))
}

/// The first-pass walker reads this real ignore file. Put the pipe itself
/// outside the workspace so replacing it cannot cause a second watcher scan.
fn discovery_gate(workspace: &Path, outside: &Path) -> Result<PathBuf> {
    let pipe = outside.join("ignore-rules");
    let created = std::process::Command::new("mkfifo").arg(&pipe).status()?;
    ensure!(created.success(), "mkfifo exited {created}");
    symlink(&pipe, workspace.join(".ignore"))?;
    Ok(pipe)
}

/// Requires a live server still preparing its first report.
fn check_pending(mcp: &mut McpHandle) -> Result<()> {
    let response = request_duplicates_summary(mcp, PAGE_LIMIT)?;
    let (error, message) = error_and_message(&response)?;
    ensure!(
        error.get("code").and_then(serde_json::Value::as_i64) == Some(ANALYSIS_PENDING),
        "{response}"
    );
    ensure!(
        message.contains("first analysis is in progress"),
        "{message}"
    );
    Ok(())
}

/// Verifies the published clone paths, kinds, ranks and occurrence counts.
fn check_fixture_clones(mcp: &mut McpHandle) -> Result<()> {
    let page = call_tool(
        mcp,
        DUPLICATES,
        &json!({"limit": PAGE_LIMIT, "detail": "full"}),
    )?;
    crate::query_kinds::assert_nearly_identical_page(&page)
}

#[test]
fn first_scan_accepts_editor_and_mcp_before_publishing_real_clones() -> Result<()> {
    let workspace = copied_fixture()?;
    let outside = tempfile::tempdir()?;
    let pipe = discovery_gate(workspace.path(), outside.path())?;
    let mut mcp = initialized_mcp(workspace.path())?;
    let missing = request_duplicates_summary(&mut mcp, PAGE_LIMIT)?;
    let (offline, message) = error_and_message(&missing)?;
    ensure!(
        offline.get("code").and_then(serde_json::Value::as_i64) == Some(BACKEND_ERROR)
            && message.contains("LSP is not running"),
        "{missing}"
    );
    let (_lsp, handshake) = editor_connection(workspace.path(), &["running", "idle"])?;
    let open_pipe = pipe.clone();
    let writer = background(move || Ok(File::options().write(true).open(open_pipe)?))
        .recv_timeout(SOCKET_TIMEOUT)
        .context("discovery never opened the ignore file")??;
    handshake
        .recv_timeout(SOCKET_TIMEOUT)
        .context("editor initialize blocked on first scan")??;
    let mut mcp = background(move || {
        check_pending(&mut mcp)?;
        Ok(mcp)
    })
    .recv_timeout(SOCKET_TIMEOUT)
    .context("MCP query blocked on first scan")??;
    let regular = outside.path().join("empty");
    fs::write(&regular, [])?;
    fs::rename(regular, pipe)?;
    drop(writer);
    handshake
        .recv_timeout(SOCKET_TIMEOUT)
        .context("released scan never published idle")??;
    check_fixture_clones(&mut mcp)
}

#[test]
fn failed_first_scan_reports_configuration_error_to_connected_mcp() -> Result<()> {
    let workspace = copied_fixture()?;
    fs::write(workspace.path().join(".deslop.toml"), "[broken")?;
    let (_lsp, handshake) = editor_connection(workspace.path(), &["errored"])?;
    handshake
        .recv_timeout(SOCKET_TIMEOUT)
        .context("editor initialize failed with invalid scan configuration")??;
    let root = workspace.path().to_path_buf();
    background(move || {
        let mut mcp = initialized_mcp(&root)?;
        let frame = request_duplicates_summary(&mut mcp, PAGE_LIMIT)?;
        let (error, message) = error_and_message(&frame)?;
        ensure!(
            error.get("code").and_then(serde_json::Value::as_i64) == Some(BACKEND_ERROR),
            "{frame}"
        );
        ensure!(
            message.contains(".deslop.toml") && message.contains("parse"),
            "{frame}"
        );
        ensure!(
            error.get("data").is_none(),
            "a live server must not suggest launching another instance: {frame}"
        );
        Ok(())
    })
    .recv_timeout(SOCKET_TIMEOUT)
    .context("first scan did not report its failure")?
}

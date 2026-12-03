//! The live LSP→MCP chain preambles: a copied fixture, a running
//! `deslop-lsp`, and an initialised `deslop-mcp` bound to it, in the
//! combinations the suites start from — plus the Beta edit and the
//! rescan call they make once it is up ([MCP-IPC-CLIENT], [LIVE-IPC-TCP]).
//!
//! Every helper here returns the workspace and the LSP's kill-on-drop
//! guard, so a suite binds both to live locals for its whole
//! conversation; dropping either early deletes the workspace or kills
//! the LSP mid-test.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context, Result};
use lsp_child::ChildKillOnDrop;
use serde_json::{json, Value};
use tempfile::TempDir;

use super::{
    copied_fixture, lsp_child, spawn_lsp_with_args, structured_content, value_array, wait_for_path,
    McpHandle, SOCKET_TIMEOUT,
};

/// Workspace-relative path of the live-report state file the LSP publishes.
pub const LIVE_REPORT_STATE_FILE: &str = ".deslop/cache/live-report.json";

/// The LSP startup flag that moves its IPC endpoint onto TCP loopback.
const TCP_TRANSPORT_FLAG: &str = "--ipc-transport";

/// The argument selecting the TCP transport.
const TCP_TRANSPORT: &str = "tcp";

/// `Beta.cs`, the fixture file the rescan suites overwrite to force a
/// re-analysis.
pub const BETA_FILE: &str = "Beta.cs";

/// A class sharing no normalised subtree with the rest of the fixture:
/// written over `Beta.cs`, it removes the Beta clone on the next pass.
pub const UNIQUE_CLASS_BODY: &[u8] = b"namespace Solo { class Only { public int Go() => 1; } }\n";

/// Spawns + initializes an MCP child against `root`.
pub fn initialized_mcp(root: &Path) -> Result<McpHandle> {
    let mut mcp = McpHandle::spawn(root)?;
    initialize_mcp(&mut mcp)?;
    Ok(mcp)
}

/// Performs the MCP `initialize` request for an already-spawned client.
pub fn initialize_mcp(mcp: &mut McpHandle) -> Result<()> {
    let response = mcp.rpc.initialize("phase5-e2e")?;
    ensure!(
        response.get("error").is_none(),
        "MCP initialize failed: {response}"
    );
    Ok(())
}

/// Waits for the LSP to publish its live-report state file under `workspace`,
/// then returns an initialized MCP handle.
pub fn wait_for_state_then_init_mcp(workspace: &Path) -> Result<McpHandle> {
    let state_file = workspace.join(LIVE_REPORT_STATE_FILE);
    wait_for_path(&state_file, SOCKET_TIMEOUT).context("wait for state file")?;
    initialized_mcp(workspace)
}

/// Calls the `rescan` MCP tool and returns the structured payload.
pub fn rescan_call(mcp: &mut McpHandle, paths: &[String]) -> Result<Value> {
    let response = mcp.request(
        "tools/call",
        &json!({
            "name": "rescan",
            "arguments": {
                "paths": paths,
                "limit": 8,
            }
        }),
    )?;
    structured_content(&response, "rescan")
}

/// A copied fixture with a live LSP (its IPC endpoint bound) and an
/// initialised MCP child bound to it: the live-chain preamble the
/// MCP-over-LSP suites share.
pub fn live_mcp_on_fixture() -> Result<(TempDir, ChildKillOnDrop, McpHandle)> {
    let (workspace, lsp, _socket) = lsp_child::lsp_workspace_with_socket()?;
    let mcp = initialized_mcp(workspace.path())?;
    Ok((workspace, lsp, mcp))
}

/// An initialised MCP child over an empty workspace with no LSP: for the
/// suites that exercise the engine-absent error and recovery paths.
pub fn mcp_without_lsp() -> Result<(TempDir, McpHandle)> {
    let workspace = TempDir::new()?;
    let mcp = initialized_mcp(workspace.path())?;
    Ok((workspace, mcp))
}

/// A copied fixture with a live LSP and an initialised MCP, started after
/// the LSP published its state file: the preamble of the suites that edit
/// the workspace once the chain is up.
pub fn live_mcp_after_state_file() -> Result<(TempDir, ChildKillOnDrop, McpHandle)> {
    let (workspace, lsp) = lsp_child::fixture_with_lsp()?;
    let mcp = wait_for_state_then_init_mcp(workspace.path())?;
    Ok((workspace, lsp, mcp))
}

/// [`live_mcp_after_state_file`] over the TCP loopback transport, for the
/// suites that prove the transport-agnostic path; `prepare` writes whatever
/// the workspace needs before the LSP starts.
pub fn tcp_live_mcp_after_state_file(
    prepare: impl FnOnce(&Path) -> Result<()>,
) -> Result<(TempDir, ChildKillOnDrop, McpHandle)> {
    let workspace = copied_fixture()?;
    prepare(workspace.path())?;
    let lsp = spawn_lsp_with_args(workspace.path(), &[TCP_TRANSPORT_FLAG, TCP_TRANSPORT])?;
    let guard = ChildKillOnDrop(lsp);
    let mcp = wait_for_state_then_init_mcp(workspace.path())?;
    Ok((workspace, guard, mcp))
}

/// A copied fixture with a live LSP that has published its seed cache:
/// for the suites that measure the cache file itself. Returns the
/// workspace, the LSP guard and the cache's path.
pub fn lsp_with_seed_cache() -> Result<(TempDir, ChildKillOnDrop, PathBuf)> {
    let (workspace, lsp) = lsp_child::fixture_with_lsp()?;
    let state_file = workspace.path().join(LIVE_REPORT_STATE_FILE);
    wait_for_path(&state_file, SOCKET_TIMEOUT).context("wait for seed cache")?;
    Ok((workspace, lsp, state_file))
}

/// Overwrites `Beta.cs` under `workspace` with [`UNIQUE_CLASS_BODY`] and
/// returns the file's path, ready for the `paths` of a rescan call.
pub fn overwrite_beta_with_unique_class(workspace: &Path) -> Result<PathBuf> {
    let beta = workspace.join(BETA_FILE);
    fs::write(&beta, UNIQUE_CLASS_BODY).context("overwrite Beta.cs")?;
    Ok(beta)
}

/// A live chain whose MCP has already rescanned into a non-empty baseline:
/// the preamble of the suites that edit files and compare a later page
/// against that baseline. Keep the session bound for the whole conversation.
pub struct BaselineSession {
    /// The copied fixture the edits land in.
    pub workspace: TempDir,
    /// Kill-on-drop guard for the LSP process.
    pub lsp: ChildKillOnDrop,
    /// The initialised MCP child.
    pub mcp: McpHandle,
    /// The baseline rescan payload, for failure messages.
    pub baseline: Value,
    /// The clusters of the baseline page.
    pub baseline_clusters: Vec<Value>,
}

/// Starts [`live_mcp_after_state_file`] and rescans once, requiring the page
/// to hold at least one cluster; `empty_note` says why the suite cannot
/// proceed without one.
pub fn live_mcp_with_baseline(empty_note: &str) -> Result<BaselineSession> {
    let (workspace, lsp, mut mcp) = live_mcp_after_state_file()?;
    let baseline = rescan_call(&mut mcp, &[])?;
    let baseline_clusters = value_array(&baseline, "/page/clusters")?;
    ensure!(!baseline_clusters.is_empty(), "{empty_note}: {baseline}");
    Ok(BaselineSession {
        workspace,
        lsp,
        mcp,
        baseline,
        baseline_clusters,
    })
}

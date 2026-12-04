//! [Deslop#151] When the LSP IPC socket is missing, the error
//! surfaced to the MCP client must include the absolute path the
//! backend tried to connect to.
//!
//! Without this, a user whose MCP was launched with `--root .` against
//! the wrong cwd sees `MCP error -32004: LSP is not running` and has
//! no way to tell that the MCP and LSP are pointed at different roots.
//! The enriched message names the directory so the mismatch is
//! immediately visible.

#![cfg(unix)]

use anyhow::{ensure, Result};
use common::{
    error_and_message, expected_socket_fragment, mcp_without_lsp, request_duplicates_summary,
};

use crate::common;

/// Clusters requested per page; the error path never reads them.
const PAGE_LIMIT: u64 = 5;

#[test]
fn issue_151_top_offenders_error_names_socket_path_when_lsp_absent() -> Result<()> {
    let (workspace, mut mcp) = mcp_without_lsp()?;
    // Intentionally do NOT spawn an LSP. The socket file is absent.
    let response = request_duplicates_summary(&mut mcp, PAGE_LIMIT)?;
    let (_error, message) = error_and_message(&response)?;

    let socket_fragment = expected_socket_fragment(workspace.path())?;
    ensure!(
        message.contains(&socket_fragment),
        "error must name the exact socket path so users hit by --root mismatch can diagnose ([Deslop#151]): {message}"
    );
    ensure!(
        message.contains("--root"),
        "error must mention --root so the next debugging step is obvious: {message}"
    );
    Ok(())
}

//! Regression test for issue #135.
//!
//! Inside one MCP session, the `generation` returned by `rescan` must
//! match the `generation` returned by the immediately following
//! `duplicates` and `session`. Agents use this counter to detect
//! stale results — three different counters in the same session means
//! they cannot tell which MCP result reflects the current codebase.

#![cfg(unix)]

use anyhow::{anyhow, ensure, Result};
use common::{
    call_tool, live_mcp_after_state_file, overwrite_beta_with_unique_class, structured_content,
    McpHandle,
};
use serde_json::{json, Value};

use crate::common;

/// The page a rescan asks for when only the generation matters.
const ONE_CLUSTER_PAGE: u64 = 1;

/// Issue #135: `rescan`, `session`, and `duplicates` must all
/// report the same `generation` for the same report state.
#[test]
fn issue_135_rescan_generation_matches_report_get_and_session_config() -> Result<()> {
    let (workspace, _lsp_guard, mut mcp) = live_mcp_after_state_file()?;

    // Edit Beta.cs so the LSP must do at least one re-analysis when
    // rescan asks it to refresh. This bumps the LSP-internal generation
    // counter past the MCP backend's local counter, exposing the bug.
    let beta = overwrite_beta_with_unique_class(workspace.path())?;

    let rescan_structured = call_tool(
        &mut mcp,
        "rescan",
        &json!({
            "paths": std::slice::from_ref(&beta),
            "n": ONE_CLUSTER_PAGE
        }),
    )?;
    let rescan_generation = read_generation(&rescan_structured, "rescan", &rescan_structured)?;

    let session = mcp.request("tools/call", &json!({ "name": "session", "arguments": {} }))?;
    let session_structured = structured_content(&session, "session")?;
    let session_generation = read_generation(&session_structured, "session", &session)?;

    let report = call_report_get(&mut mcp)?;
    let report_structured = structured_content(&report, "duplicates")?;
    let report_generation = read_generation(&report_structured, "duplicates", &report)?;

    ensure!(
        rescan_generation == session_generation,
        "issue #135: rescan generation ({rescan_generation}) must match the next session generation ({session_generation}); rescan={rescan_structured} session={session_structured}"
    );
    ensure!(
        rescan_generation == report_generation,
        "issue #135: rescan generation ({rescan_generation}) must match the next duplicates generation ({report_generation}); rescan={rescan_structured} report={report_structured}"
    );
    Ok(())
}

fn call_report_get(mcp: &mut McpHandle) -> Result<Value> {
    mcp.request(
        "tools/call",
        &json!({
            "name": "duplicates",
            "arguments": { "offset": 0, "limit": 0 }
        }),
    )
}

fn read_generation(structured: &Value, tool: &str, response: &Value) -> Result<u64> {
    structured
        .get("generation")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            anyhow!("{tool} structured content missing numeric generation: structured={structured} response={response}")
        })
}

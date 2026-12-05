//! MCP resource tests: `resources/list` / `resources/read` over the
//! `deslop://report` and `deslop://schema` uris, and the schema-doc
//! tool that serves the same markdown ([MCP-RESOURCES]).

use anyhow::{anyhow, Context, Result};
use common::{
    mcp_calls::{call_tool, structured_tool_result},
    mcp_child::{spawn_and_init, McpChild},
    mcp_wire::{CLUSTERS_POINTER, REPORT_URI, SCHEMA_DOC_FIELD, SCHEMA_DOC_TOOL},
    mcp_without_lsp, tool_by_name, value_array, value_get, McpHandle,
};

use crate::common;

use serde_json::{json, Value};

/// MCP resource uri: the report-schema markdown.
const SCHEMA_URI: &str = "deslop://schema";
/// JSON pointer: the text body a `resources/read` serves.
const CONTENT_TEXT_POINTER: &str = "/result/contents/0/text";
/// JSON-RPC method: read one resource.
const RESOURCES_READ_METHOD: &str = "resources/read";
/// Small page limit for the schema-inlining checks.
const SCHEMA_TEST_PAGE_LIMIT: u64 = 2;
/// Floor the schema markdown's length must clear (it is the full
/// report schema document).
const SCHEMA_DOC_MIN_CHARS: usize = 1_000;

/// Extracts the text body from a `resources/read` JSON-RPC response.
fn extract_resource_text(response: &Value, uri: &str) -> Result<String> {
    value_get(response, CONTENT_TEXT_POINTER)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("{uri} resource must serve a text body: {response}"))
}

/// Extracts `schema_doc` markdown text from a structured `schema-doc` payload.
fn extract_schema_doc(payload: &Value) -> Result<String> {
    value_get(payload, "/schema_doc")?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("schema-doc payload must include schema_doc text"))
}

/// The text body a `resources/read` of `uri` serves.
fn resource_text(child: &mut McpChild, uri: &str) -> Result<String> {
    let response = child.request(RESOURCES_READ_METHOD, &json!({ "uri": uri }))?;
    extract_resource_text(&response, uri)
}

/// Calls `schema-doc` on an `McpHandle` and returns its markdown text.
fn offline_schema_doc(mcp: &mut McpHandle) -> Result<String> {
    let response = mcp.request(
        "tools/call",
        &json!({ "name": SCHEMA_DOC_TOOL, "arguments": {} }),
    )?;
    let result = response
        .get("result")
        .ok_or_else(|| anyhow!("schema-doc failed: {response}"))?;
    extract_schema_doc(&structured_tool_result(result)?)
}

/// Reads a resource URI on an `McpHandle` and returns its text body.
fn offline_resource_text(mcp: &mut McpHandle, uri: &str) -> Result<String> {
    let response = mcp.request(RESOURCES_READ_METHOD, &json!({ "uri": uri }))?;
    extract_resource_text(&response, uri)
}

#[test]
fn template_discovery_leaves_fixed_resources_listable_and_readable() -> Result<()> {
    // [MCP-RESOURCES-TEMPLATES]
    let mut child = spawn_and_init()?;
    let templates = child.request("resources/templates/list", &json!({}))?;
    assert_eq!(
        templates.get("result"),
        Some(&json!({ "resourceTemplates": [] })),
        "{templates}"
    );
    assert_fixed_resources_listed(&mut child)?;
    let report: Value = serde_json::from_str(&resource_text(&mut child, REPORT_URI)?)?;
    assert!(value_get(&report, CLUSTERS_POINTER)?.is_array());
    assert!(resource_text(&mut child, SCHEMA_URI)?.len() > SCHEMA_DOC_MIN_CHARS);
    let _ = child.finish();
    Ok(())
}

fn assert_fixed_resources_listed(child: &mut McpChild) -> Result<()> {
    let response = child.request("resources/list", &json!({}))?;
    let resources = value_array(&response, "/result/resources").context("resources list")?;
    let uris: Vec<String> = resources
        .iter()
        .filter_map(|resource| {
            resource
                .get("uri")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect();
    assert!(
        uris.iter().any(|uri| uri == REPORT_URI),
        "report uri missing: {uris:?}"
    );
    assert!(
        uris.iter().any(|uri| uri == SCHEMA_URI),
        "schema uri missing: {uris:?}"
    );
    Ok(())
}

#[test]
fn resources_list_returns_report_and_schema_uris() -> Result<()> {
    let mut child = spawn_and_init()?;
    assert_fixed_resources_listed(&mut child)?;
    let _ = child.finish();
    Ok(())
}

#[test]
fn resources_read_report_returns_parseable_json() -> Result<()> {
    let mut child = spawn_and_init()?;
    let text = resource_text(&mut child, REPORT_URI)?;
    let parsed: Value = serde_json::from_str(&text)?;
    assert!(value_get(&parsed, CLUSTERS_POINTER)?.is_array());
    let _ = child.finish();
    Ok(())
}

#[test]
fn resources_read_schema_returns_markdown_body() -> Result<()> {
    let mut child = spawn_and_init()?;
    let text = resource_text(&mut child, SCHEMA_URI)?;
    assert!(!text.is_empty(), "schema_doc must not be empty");
    let _ = child.finish();
    Ok(())
}

#[test]
fn resources_read_unknown_uri_errors() -> Result<()> {
    common::mcp_calls::assert_method_rejects_invalid_params(
        RESOURCES_READ_METHOD,
        &json!({ "uri": "deslop://invalid" }),
    )
}

#[test]
fn issue_110_duplicates_pages_omit_schema_doc_and_schema_doc_tool_serves_it() -> Result<()> {
    let mut child = spawn_and_init()?;
    let duplicates = structured_tool_result(&call_tool(
        &mut child,
        "duplicates",
        &json!({ "offset": 0, "limit": SCHEMA_TEST_PAGE_LIMIT }),
    )?)?;
    assert!(
        duplicates.get(SCHEMA_DOC_FIELD).is_none(),
        "issue #110/#111: duplicates must not inline repeated schema_doc; got {} chars",
        duplicates
            .get(SCHEMA_DOC_FIELD)
            .and_then(Value::as_str)
            .map_or(0, str::len)
    );
    let filtered = structured_tool_result(&call_tool(
        &mut child,
        "duplicates",
        &json!({
            "offset": 0,
            "limit": SCHEMA_TEST_PAGE_LIMIT,
            "severities": ["warning"],
        }),
    )?)?;
    assert!(
        filtered.get(SCHEMA_DOC_FIELD).is_none(),
        "issue #110/#111: filtered duplicates pages must not inline repeated schema_doc; got {} chars",
        filtered
            .get(SCHEMA_DOC_FIELD)
            .and_then(Value::as_str)
            .map_or(0, str::len)
    );
    let tools_response = child.request("tools/list", &json!({}))?;
    let tools = value_array(&tools_response, "/result/tools").context("tools list")?;
    let schema_tool = tool_by_name(
        &tools,
        SCHEMA_DOC_TOOL,
        "schema-doc must be listed as the one-shot schema tool",
    )?;
    assert_eq!(
        schema_tool.pointer("/inputSchema/properties"),
        Some(&json!({})),
        "schema-doc must take no arguments: {schema_tool}"
    );
    let schema_payload =
        structured_tool_result(&call_tool(&mut child, SCHEMA_DOC_TOOL, &json!({}))?)?;
    let schema_doc_value = value_get(&schema_payload, "/schema_doc")?;
    let schema_doc = schema_doc_value
        .as_str()
        .ok_or_else(|| anyhow!("schema-doc payload must include schema_doc text"))?;
    assert!(
        schema_doc.len() > SCHEMA_DOC_MIN_CHARS,
        "schema-doc must return the full report schema markdown, got {} chars",
        schema_doc.len()
    );
    let resource_doc = resource_text(&mut child, SCHEMA_URI)?;
    assert_eq!(
        schema_doc, resource_doc,
        "schema-doc tool and deslop://schema resource must serve the same markdown"
    );
    let _ = child.finish();
    Ok(())
}

#[test]
fn schema_doc_and_schema_resource_answer_without_a_running_lsp() -> Result<()> {
    // [MCP-RESOURCES] / #643: schema markdown is static and must not
    // require a live deslop-lsp session.
    let (_workspace, mut offline) = mcp_without_lsp()?;
    let offline_tool = offline_schema_doc(&mut offline)?;
    let offline_resource = offline_resource_text(&mut offline, SCHEMA_URI)?;
    assert!(
        offline_tool.len() > SCHEMA_DOC_MIN_CHARS,
        "offline schema-doc must return the full markdown, got {} chars",
        offline_tool.len()
    );
    assert_eq!(
        offline_tool, offline_resource,
        "offline schema-doc and deslop://schema must match"
    );
    let report_err = offline.request(RESOURCES_READ_METHOD, &json!({ "uri": REPORT_URI }))?;
    assert!(
        report_err.get("error").is_some(),
        "deslop://report must still fail when no LSP is running: {report_err}"
    );
    let mut live = spawn_and_init()?;
    let live_payload = structured_tool_result(&call_tool(&mut live, SCHEMA_DOC_TOOL, &json!({}))?)?;
    let live_tool = extract_schema_doc(&live_payload)?;
    assert_eq!(
        offline_tool, live_tool,
        "offline schema-doc must match the live server's schema-doc"
    );
    let _ = live.finish();
    Ok(())
}

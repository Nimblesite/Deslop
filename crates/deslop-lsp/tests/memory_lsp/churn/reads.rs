//! The request surface an editor and its agents read after every pass:
//! report reads, editor surfaces and measuring requests.

use std::path::Path;

use anyhow::{Context, Result};
use deslop_lsp::server::Session;
use serde_json::{Value, json};

use super::{EDITED_FILE, request, uri_string};

/// The live report as JSON, read through `deslop/reportGet`.
pub(super) async fn report_get(session: &Session, next_id: &mut i64) -> Result<Value> {
    *next_id = next_id.saturating_add(1);
    let report = request(session, *next_id, "deslop/reportGet", json!({})).await?;
    Ok(report)
}

/// The report reads the VSIX issues after every pass.
pub(super) async fn report_reads(
    session: &Session,
    next_id: &mut i64,
    report: &Value,
) -> Result<()> {
    for (method, params) in [
        ("deslop/reportDelta", json!({ "sinceGeneration": 1 })),
        ("deslop/sessionConfig", json!({})),
        ("deslop/cpuReport", json!({})),
        ("deslop/reportSchemaDoc", json!({})),
        (
            "deslop/virtualDocument",
            json!({ "uri": "deslop://schema" }),
        ),
        (
            "deslop/virtualDocument",
            json!({ "uri": format!("deslop://cluster/{}", cluster_id(report)?) }),
        ),
    ] {
        *next_id = next_id.saturating_add(1);
        let _reply = request(session, *next_id, method, params).await?;
    }
    Ok(())
}

/// The first cluster's stable id.
fn cluster_id(report: &Value) -> Result<&str> {
    report
        .pointer("/clusters/0/id")
        .and_then(Value::as_str)
        .context("report holds a cluster id")
}

/// A byte offset field of `value`, as a `usize`.
fn byte_field(value: &Value, field: &str) -> Result<usize> {
    value
        .get(field)
        .and_then(Value::as_u64)
        .with_context(|| format!("occurrence {field}"))?
        .try_into()
        .with_context(|| format!("occurrence {field} fits"))
}

/// The first cluster's first occurrence: its path and byte range.
fn first_occurrence(report: &Value) -> Result<(String, usize, usize)> {
    let occurrence = first_occurrence_value(report)?;
    let path = occurrence
        .get("path")
        .and_then(Value::as_str)
        .context("occurrence path")?
        .to_owned();
    Ok((
        path,
        byte_field(occurrence, "start_byte")?,
        byte_field(occurrence, "end_byte")?,
    ))
}

/// `textDocument/diagnostic` and `textDocument/codeLens` for `uri`.
fn editor_document_reads(uri: &str) -> Vec<(&'static str, Value)> {
    let document = json!({ "textDocument": { "uri": uri } });
    vec![
        ("textDocument/diagnostic", document.clone()),
        ("textDocument/codeLens", document),
    ]
}

/// `textDocument/codeAction` over the first lines of `uri`.
fn code_action_read(uri: &str) -> (&'static str, Value) {
    (
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": uri },
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 30, "character": 0 } },
            "context": { "diagnostics": [] }
        }),
    )
}

/// `deslop/reportForFile` and `deslop/reportForRange` for `path`.
fn scoped_reads(path: &str, start: usize, end: usize) -> Vec<(&'static str, Value)> {
    vec![
        ("deslop/reportForFile", json!({ "path": path })),
        (
            "deslop/reportForRange",
            json!({ "path": path, "start_byte": start, "end_byte": end }),
        ),
    ]
}

/// Issues each `(method, params)` read in turn, requiring a successful reply.
pub(super) async fn issue(
    session: &Session,
    next_id: &mut i64,
    reads: Vec<(&str, Value)>,
) -> Result<()> {
    for (method, params) in reads {
        *next_id = next_id.saturating_add(1);
        let _reply = request(session, *next_id, method, params).await?;
    }
    Ok(())
}

/// The editor surfaces the VSIX refreshes after every pass.
pub(super) async fn editor_reads(
    session: &Session,
    next_id: &mut i64,
    path: &Path,
    report: &Value,
) -> Result<()> {
    let uri = uri_string(path)?;
    let (_, start, end) = first_occurrence(report)?;
    let mut reads = editor_document_reads(&uri);
    reads.push(code_action_read(&uri));
    reads.extend(scoped_reads(&path.to_string_lossy(), start, end));
    issue(session, next_id, reads).await
}

/// One occurrence as an explicit comparison endpoint.
fn endpoint(occurrence: &Value) -> Result<Value> {
    let path = occurrence.get("path").context("occurrence path")?;
    Ok(json!({
        "path": path,
        "start_byte": byte_field(occurrence, "start_byte")?,
        "end_byte": byte_field(occurrence, "end_byte")?
    }))
}

/// The cluster-id lookup and the explicit pair comparison of the first two
/// occurrences.
fn cluster_reads(report: &Value) -> Result<Vec<(&'static str, Value)>> {
    let second = report
        .pointer("/clusters/0/occurrences/1")
        .context("report holds two occurrences")?;
    let pair =
        json!({ "left": endpoint(first_occurrence_value(report)?)?, "right": endpoint(second)? });
    Ok(vec![
        ("deslop/clusterById", json!({ "id": cluster_id(report)? })),
        ("deslop/pairCompare", pair),
    ])
}

/// The first occurrence of the first cluster, as JSON.
fn first_occurrence_value(report: &Value) -> Result<&Value> {
    report
        .pointer("/clusters/0/occurrences/0")
        .context("report holds an occurrence")
}

/// `duplicates/findSimilar` over the first occurrence's open range.
fn find_similar_read(report: &Value) -> Result<(&'static str, Value)> {
    let (path, start, end) = first_occurrence(report)?;
    let input = json!({ "kind": "open_range", "path": path, "start_byte": start, "end_byte": end });
    Ok(("deslop/duplicatesFindSimilar", json!({ "input": input })))
}

/// The report-exporting and setting-flipping commands, each leaving state as it found it.
fn export_commands() -> Vec<(&'static str, Value)> {
    [
        "deslop.lsp.reportJson",
        "deslop.lsp.renderHtmlReport",
        "deslop.lsp.toggleIncremental",
        "deslop.lsp.toggleIncremental",
    ]
    .into_iter()
    .map(|command| {
        (
            "workspace/executeCommand",
            json!({ "command": command, "arguments": [] }),
        )
    })
    .collect()
}

/// The measuring requests an agent issues: cluster by id, pair compare,
/// find-similar over an open range, and the report-exporting commands.
async fn agent_reads(session: &Session, next_id: &mut i64, report: &Value) -> Result<()> {
    let mut reads = cluster_reads(report)?;
    reads.push(find_similar_read(report)?);
    reads.extend(export_commands());
    issue(session, next_id, reads).await
}

/// Every read the editor and its agents issue after a pass.
pub(super) async fn request_surface(
    session: &Session,
    next_id: &mut i64,
    root: &Path,
) -> Result<()> {
    let report = report_get(session, next_id).await?;
    report_reads(session, next_id, &report).await?;
    editor_reads(session, next_id, &root.join(EDITED_FILE), &report).await?;
    agent_reads(session, next_id, &report).await
}

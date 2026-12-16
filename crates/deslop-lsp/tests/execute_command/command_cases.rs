//! One assertion block per [LSP-COMMANDS] command: what the server
//! advertises, what each command returns, and the report shapes
//! ([OUTPUT-HUMAN-HTML]) the open-report command renders.

use std::path::Path;

use anyhow::{anyhow, Result};
use deslop_lsp::{
    commands::{
        OPEN_CLUSTER, OPEN_REPORT, PICK_EMBEDDING_MODEL, REFRESH_REPORT, TOGGLE_INCREMENTAL,
    },
    jsonrpc::{Error, INVALID_PARAMS, METHOD_NOT_FOUND},
    notifications::REPORT_CHANGED,
    ClientSocket, Session,
};
use serde_json::{json, Value};

use super::{
    harness::{
        advertised_commands, assert_production_model_rows, assert_show_document,
        drain_client_frames, execute_in_process, execute_raw_in_process, only_show_request,
        requests_in, response_error,
    },
    BETA_FILE, CLUSTERS_REMOVED_POINTER, COMMAND_FIELD, NOTIFIED_GENERATION_POINTER,
    NOTIFIED_REMOVED_POINTER,
};
use crate::common::{at, at_pointer, json_array, json_u64};

pub(super) fn assert_advertised_commands(init: &Value) -> Result<()> {
    let commands = advertised_commands(init)?;
    assert_eq!(commands.len(), 7, "unexpected command list: {commands:?}");
    assert!(commands.contains(&REFRESH_REPORT.to_owned()));
    assert!(commands.contains(&OPEN_CLUSTER.to_owned()));
    assert!(commands.contains(&OPEN_REPORT.to_owned()));
    assert!(commands.contains(&"deslop.lsp.renderHtmlReport".to_owned()));
    assert!(commands.contains(&"deslop.lsp.reportJson".to_owned()));
    assert!(commands.contains(&PICK_EMBEDDING_MODEL.to_owned()));
    assert!(commands.contains(&TOGGLE_INCREMENTAL.to_owned()));
    Ok(())
}

pub(super) async fn assert_open_report_command(
    service: &mut Session,
    socket: &mut ClientSocket,
) -> Result<()> {
    let (response, shows) =
        execute_in_process(service, socket, json!({ (COMMAND_FIELD): OPEN_REPORT })).await?;
    assert_eq!(requests_in(&shows), 1, "expected one showDocument");
    assert_show_document(only_show_request(&shows)?, "deslop://report");
    assert_eq!(at_pointer(&response, "/command"), OPEN_REPORT);
    Ok(())
}

/// Executes the string-returning `command` in process, requiring it to open
/// no document, and returns what it rendered.
async fn rendered_in_process(
    service: &mut Session,
    socket: &mut ClientSocket,
    command: &str,
) -> Result<String> {
    let (response, shows) =
        execute_in_process(service, socket, json!({ (COMMAND_FIELD): command })).await?;
    assert!(
        requests_in(&shows) == 0,
        "{command} must not open documents"
    );
    response
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("{command} must return a string: {response}"))
}

pub(super) async fn assert_render_html_report_command(
    service: &mut Session,
    socket: &mut ClientSocket,
) -> Result<()> {
    let html = rendered_in_process(service, socket, "deslop.lsp.renderHtmlReport").await?;
    assert_well_formed_report_html(&html);
    assert_report_shows_real_clusters(&html);
    Ok(())
}

/// Exercises `deslop.lsp.reportJson`: the structured report the `JetBrains`
/// tool window groups natively when the IDE has no embedded browser. Locks
/// the contract that native surface depends on — a JSON string carrying a
/// worst-first `clusters` array, each cluster with a clone-type `bucket` and
/// located `occurrences` — and the lean wire shape (no `schema_doc`).
pub(super) async fn assert_report_json_command(
    service: &mut Session,
    socket: &mut ClientSocket,
) -> Result<()> {
    let json = rendered_in_process(service, socket, "deslop.lsp.reportJson").await?;
    let report: Value = serde_json::from_str(&json)?;
    assert_report_json_shape(&report)
}

/// Asserts the native-tree wire contract on a parsed `reportJson` payload.
pub(super) fn assert_report_json_shape(report: &Value) -> Result<()> {
    let first = json_array(report, "/clusters")?
        .first()
        .ok_or_else(|| anyhow!("csharp-small must yield clusters: {report}"))?;
    // Mass-only cutover: clusters carry rank and mass, never a retired
    // clone-type bucket ([MCP-TOOLS]). Pin rank presence and bucket
    // absence so the fat surface cannot leak back into the wire.
    assert!(
        first.get("rank").is_some() && first.get("severity").is_some(),
        "cluster needs its mass-ranked surface: {first}"
    );
    assert!(
        first.get("bucket").is_none(),
        "retired clone-type bucket must not leak into the wire: {first}"
    );
    let path = first.pointer("/occurrences/0/path").and_then(Value::as_str);
    assert!(path.is_some(), "cluster occurrence needs a path: {first}");
    let schema_doc = report.get("schema_doc").and_then(Value::as_str);
    assert!(
        schema_doc.is_none_or(str::is_empty),
        "reportJson must strip schema_doc for the lean wire shape",
    );
    Ok(())
}

/// Asserts the rendered report is not an empty styled shell but carries the
/// fixture's real worst-offender: the `csharp-small` clone is two renamed copies
/// of one method, so a populated `cluster-card` element — with a title, the
/// two-occurrence count, and a real source path — must appear. This is the exact
/// content every editor panel (the VS Code webview, the IDE tool window) displays,
/// so it guards against the "panel shows nothing" regression at the data source
/// ([OUTPUT-HUMAN-HTML]).
pub(super) fn assert_report_shows_real_clusters(html: &str) {
    assert!(
        html.contains("<article class=\"cluster-card"),
        "report must render a populated cluster-card element, not just the stylesheet rule"
    );
    assert!(
        html.contains("cluster-card__title"),
        "the populated cluster card must carry its title heading"
    );
    assert!(
        html.contains("2 occurrences"),
        "the csharp-small clone spans exactly two occurrences: {}",
        html.get(..html.len().min(160)).unwrap_or(html)
    );
    assert!(
        html.contains("Alpha.cs") || html.contains("Beta.cs"),
        "the card must reference a real fixture occurrence (Alpha.cs / Beta.cs)"
    );
}

/// Asserts the rendered string is the self-contained, CSS-bearing HTML
/// document the editor clients open in a browser tab ([OUTPUT-HUMAN-HTML]).
pub(super) fn assert_well_formed_report_html(html: &str) {
    assert!(
        html.starts_with("<!doctype html"),
        "report must be a full HTML document: {}",
        html.get(..html.len().min(48)).unwrap_or(html)
    );
    assert!(
        html.contains("data-theme=\"dark\""),
        "report must carry the dark-theme attribute the design system targets"
    );
    assert!(
        html.contains("class=\"report-shell\""),
        "report body must use the styled report-shell container"
    );
    assert!(
        html.contains(".report-shell{max-width:"),
        "report must inline its stylesheet so it renders offline with CSS"
    );
    assert!(
        html.contains(".cluster-card{"),
        "report must inline the cluster-card styling"
    );
    assert!(
        html.trim_end().ends_with("</html>"),
        "report must be a well-formed, fully-closed document"
    );
}

pub(super) async fn assert_open_cluster_command(
    service: &mut Session,
    socket: &mut ClientSocket,
) -> Result<()> {
    let (response, shows) = execute_in_process(
        service,
        socket,
        json!({ (COMMAND_FIELD): OPEN_CLUSTER, "arguments": ["abc123"] }),
    )
    .await?;
    assert_eq!(requests_in(&shows), 1, "expected one cluster open");
    assert_show_document(only_show_request(&shows)?, "deslop://cluster/abc123");
    assert_eq!(at_pointer(&response, "/shown"), true);
    Ok(())
}

pub(super) async fn assert_toggle_incremental_command(
    service: &mut Session,
    socket: &mut ClientSocket,
) -> Result<()> {
    let (response, shows) = execute_in_process(
        service,
        socket,
        json!({ (COMMAND_FIELD): TOGGLE_INCREMENTAL }),
    )
    .await?;
    assert!(requests_in(&shows) == 0, "toggle must not open documents");
    assert_eq!(at_pointer(&response, "/incremental"), false);
    Ok(())
}

pub(super) async fn assert_pick_embedding_model_command(
    service: &mut Session,
    socket: &mut ClientSocket,
) -> Result<()> {
    let (response, shows) = execute_in_process(
        service,
        socket,
        json!({ (COMMAND_FIELD): PICK_EMBEDDING_MODEL }),
    )
    .await?;
    assert!(
        requests_in(&shows) == 0,
        "model picker must not open documents"
    );
    assert_production_model_rows(json_array(&response, "/models")?);
    Ok(())
}

/// Runs a `command` the server must refuse, proves it never contacted the
/// client, and returns the error it answered with.
async fn refused_command(
    service: &mut Session,
    socket: &mut ClientSocket,
    command: Value,
) -> Result<Error> {
    let (response, requests) = execute_raw_in_process(service, socket, command).await?;
    assert!(
        requests_in(&requests) == 0,
        "a refused command must not contact the client"
    );
    response_error(response)
}

pub(super) async fn assert_open_cluster_invalid_id(
    service: &mut Session,
    socket: &mut ClientSocket,
) -> Result<()> {
    let error = refused_command(
        service,
        socket,
        json!({ (COMMAND_FIELD): OPEN_CLUSTER, "arguments": ["bad/id"] }),
    )
    .await?;
    assert_eq!(error.code, INVALID_PARAMS);
    assert_eq!(
        error.data,
        Some(Value::String(
            "deslop.lsp.openCluster requires a cluster id".to_owned()
        ))
    );
    Ok(())
}

pub(super) async fn assert_unknown_command(
    service: &mut Session,
    socket: &mut ClientSocket,
) -> Result<()> {
    let error = refused_command(
        service,
        socket,
        json!({ (COMMAND_FIELD): "deslop.unknown" }),
    )
    .await?;
    assert_eq!(error.code, METHOD_NOT_FOUND);
    Ok(())
}

pub(super) async fn assert_refresh_report_command(
    service: &mut Session,
    socket: &mut ClientSocket,
) -> Result<()> {
    let (response, shows) =
        execute_in_process(service, socket, json!({ (COMMAND_FIELD): REFRESH_REPORT })).await?;
    assert!(requests_in(&shows) == 0, "refresh must not open documents");
    assert_eq!(at_pointer(&response, "/command"), REFRESH_REPORT);
    assert!(response.pointer("/generation").is_some());
    assert!(response.pointer("/clustersAdded").is_some());
    Ok(())
}

/// [LSP-COMMANDS] [LIVE-NOTIFICATIONS] [PRINCIPLES-LIVE-IS-REACTIVE]
/// `assert_refresh_report_command` above proves a no-change refresh stays
/// silent. This proves the other half: a refresh whose delta actually retires
/// a cluster must push `deslop/reportChanged`, naming the generation it
/// advanced to and reporting the same removal count the command result does.
/// Without this the notification could be unwired entirely and every existing
/// assertion would still pass, because an empty delta returns before it.
pub(super) async fn assert_refresh_after_edit_notifies_report_changed(
    service: &mut Session,
    socket: &mut ClientSocket,
    workspace_root: &Path,
) -> Result<()> {
    std::fs::remove_file(workspace_root.join(BETA_FILE))?;
    let (response, during_call) =
        execute_in_process(service, socket, json!({ (COMMAND_FIELD): REFRESH_REPORT })).await?;
    let mut client_frames = during_call;
    client_frames.extend(drain_client_frames(socket));
    let removed = json_u64(&response, CLUSTERS_REMOVED_POINTER)?;
    assert!(
        removed > 0,
        "deleting {BETA_FILE} must retire the fixture's cluster: {response}"
    );
    let changed = client_frames
        .iter()
        .find(|frame| at(frame, "method") == REPORT_CHANGED)
        .ok_or_else(|| {
            anyhow!("a refresh that removed {removed} cluster(s) pushed no {REPORT_CHANGED}: {client_frames:?}")
        })?;
    assert!(
        json_u64(changed, NOTIFIED_GENERATION_POINTER)? > 0,
        "{REPORT_CHANGED} must name the generation it advanced to: {changed}"
    );
    assert_eq!(
        at_pointer(changed, NOTIFIED_REMOVED_POINTER),
        removed,
        "{REPORT_CHANGED} summary must agree with the command result: {changed}"
    );
    Ok(())
}

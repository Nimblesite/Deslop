//! `workspace/executeCommand` support for editor-neutral LSP commands
//! ([LSP-COMMANDS]).

use deslop_core::{
    live::{AnalysisSession, ChangeSummary, LiveApi, LiveError, ReportChangedNotification},
    render::render_html,
    report::{Report, LIVE_WIRE_OCCURRENCE_CAP},
};
use lsp_types::{
    ExecuteCommandOptions, ExecuteCommandParams, ShowDocumentParams, Uri, WorkDoneProgressOptions,
};
use serde_json::{json, Value};

use crate::{
    backend::LspBackend,
    jsonrpc::{self, Error, LspResult},
};

/// JSON-RPC field naming the command in an `executeCommand` request.
const COMMAND_FIELD: &str = "command";

/// Forces a full report refresh.
pub const REFRESH_REPORT: &str = "deslop.lsp.refreshReport";
/// Opens the current report virtual document.
pub const OPEN_REPORT: &str = "deslop.lsp.openReport";
/// Renders the live report as a standalone HTML document and returns it
/// so the client can show it in an in-editor browser tab ([LSP-COMMANDS]).
pub const RENDER_HTML_REPORT: &str = "deslop.lsp.renderHtmlReport";
/// Returns the live structured report as a JSON string so a client without
/// an embedded browser (the `JetBrains` tool window on a JCEF-less IDE such as
/// Android Studio) can render the worst offenders natively instead of the
/// HTML surface ([LSP-COMMANDS], [OUTPUT-SCHEMA-JSON]).
pub const REPORT_JSON: &str = "deslop.lsp.reportJson";
/// Opens a cluster virtual document by id.
pub const OPEN_CLUSTER: &str = "deslop.lsp.openCluster";
/// Returns available embedding models for a client-side picker.
pub const PICK_EMBEDDING_MODEL: &str = "deslop.lsp.pickEmbeddingModel";
/// Toggles live incremental-cache behaviour.
pub const TOGGLE_INCREMENTAL: &str = "deslop.lsp.toggleIncremental";

/// Stable command list advertised during `initialize`.
const COMMANDS: &[&str] = &[
    REFRESH_REPORT,
    OPEN_CLUSTER,
    OPEN_REPORT,
    RENDER_HTML_REPORT,
    REPORT_JSON,
    PICK_EMBEDDING_MODEL,
    TOGGLE_INCREMENTAL,
];

/// Builds the advertised command provider capability.
#[must_use]
pub fn provider() -> ExecuteCommandOptions {
    ExecuteCommandOptions {
        commands: COMMANDS
            .iter()
            .map(|command| (*command).to_owned())
            .collect(),
        work_done_progress_options: WorkDoneProgressOptions::default(),
    }
}

/// Whether executing `command` reads a measured report and must therefore
/// wait for the first cold scan to settle ([LIVE-COLD-START]).
#[must_use]
pub(crate) fn requires_first_report(command: &str) -> bool {
    matches!(
        command,
        OPEN_REPORT | RENDER_HTML_REPORT | REPORT_JSON | OPEN_CLUSTER
    )
}

/// Dispatches a documented `workspace/executeCommand` verb.
///
/// # Errors
///
/// Returns JSON-RPC errors for unknown commands, invalid command
/// arguments, invalid generated URIs, client-side `showDocument`
/// failures, or live refresh failures.
pub async fn execute(
    backend: &LspBackend,
    params: ExecuteCommandParams,
) -> LspResult<Option<Value>> {
    match params.command.as_str() {
        REFRESH_REPORT => refresh_report(backend).await,
        OPEN_REPORT => show_uri(backend, OPEN_REPORT, "deslop://report").await,
        RENDER_HTML_REPORT => render_html_report(backend).await,
        REPORT_JSON => report_json(backend).await,
        OPEN_CLUSTER => open_cluster(backend, &params.arguments).await,
        PICK_EMBEDDING_MODEL => pick_embedding_model(backend).await,
        TOGGLE_INCREMENTAL => toggle_incremental(backend).await,
        _ => Err(jsonrpc::method_not_found()),
    }
}

/// Outcome of running a full refresh against the live session, shared by the
/// LSP command and MCP IPC entry points ([LSP-COMMANDS], [LSP-IPC]).
pub(crate) struct FullRefreshOutcome {
    /// Whether the session transitioned out of seed-only mode (cold recovery).
    pub(crate) recovered: bool,
    /// Delta from the previous generation to the newly installed report.
    pub(crate) delta: deslop_core::ReportDelta,
}

/// Runs `refresh_full`, persists the seed cache on cold recovery, updates
/// readiness, and files the previous report into delta history.
pub(crate) async fn run_full_refresh(
    service: &deslop_core::live::LiveService,
) -> Result<FullRefreshOutcome, LiveError> {
    let session = service.session();
    let (recovered, previous_generation, previous_report, delta) = {
        let mut guard = session.lock().await;
        let recovered = guard.is_seed_only();
        let previous_generation = guard.generation();
        let previous_report = guard.report();
        // [LIVE-PASS-KIND] A refresh with results on screen is an update;
        // one recovering a failed first scan is a full scan.
        let delta = service.announced(
            &mut guard,
            crate::cache_seed::now_ms(),
            AnalysisSession::refresh_full,
        )?;
        if recovered {
            guard.persist_seed_cache();
        }
        drop(guard);
        (recovered, previous_generation, previous_report, delta)
    };
    service.finish_first_report(Ok(()));
    service
        .remember_snapshot(previous_generation, previous_report)
        .await;
    Ok(FullRefreshOutcome { recovered, delta })
}

/// Re-runs the full live analysis session and returns a compact summary.
async fn refresh_report(backend: &LspBackend) -> LspResult<Option<Value>> {
    let outcome = run_full_refresh(&backend.service())
        .await
        .map_err(|error| live_error(&error))?;
    let summary = ChangeSummary::from_delta(&outcome.delta);
    let notification =
        (outcome.recovered || !outcome.delta.is_empty()).then(|| ReportChangedNotification {
            generation: outcome.delta.to_generation,
            summary: summary.clone(),
        });
    backend
        .record_full_refresh(outcome.recovered, notification)
        .await;
    Ok(Some(refresh_report_reply(
        outcome.delta.to_generation,
        &summary,
    )))
}

/// Builds the compact `deslop.lsp.refreshReport` reply shared by the
/// `workspace/executeCommand` path and the MCP-facing IPC path
/// ([LSP-IPC]). Every [`ChangeSummary`] field is required on the wire:
/// the MCP `rescan` tool parses all seven counts, so a reply that omits
/// the literal-finding deltas or `worstMass` fails IPC transport
/// instead of refreshing the client's view.
pub(crate) fn refresh_report_reply(generation: u64, summary: &ChangeSummary) -> Value {
    json!({
        (COMMAND_FIELD): REFRESH_REPORT,
        "generation": generation,
        "clustersAdded": summary.clusters_added,
        "clustersRemoved": summary.clusters_removed,
        "clustersUpdated": summary.clusters_updated,
        "literalFindingsAdded": summary.literal_findings_added,
        "literalFindingsRemoved": summary.literal_findings_removed,
        "literalFindingsUpdated": summary.literal_findings_updated,
        "worstMass": summary.worst_mass,
    })
}

/// Renders the live report as a single self-contained HTML document and
/// returns it as a JSON string, so any client can open it in an embedded
/// browser tab without re-implementing the renderer ([OUTPUT-HUMAN-HTML]).
async fn render_html_report(backend: &LspBackend) -> LspResult<Option<Value>> {
    let report = backend.service().report_get().await;
    let html = render_html(&report, Some(backend.workspace_root()), false);
    Ok(Some(Value::String(html)))
}

/// Serialises the live report in its lean wire shape (occurrence-capped,
/// `schema_doc` stripped) to a JSON string, so a native client can group the
/// worst offenders without an embedded browser ([OUTPUT-SCHEMA-JSON]). The
/// string is double-encoded inside the JSON-RPC result exactly like
/// [`render_html_report`], so both share the client's string coercion.
async fn report_json(backend: &LspBackend) -> LspResult<Option<Value>> {
    let report = backend.service().report_get().await;
    let slim: Report = (*report)
        .clone()
        .truncate_for_wire(LIVE_WIRE_OCCURRENCE_CAP);
    let json = serde_json::to_string(&slim).map_err(|error| serialisation_error(&error))?;
    Ok(Some(Value::String(json)))
}

/// Maps a report serialisation failure onto a JSON-RPC internal error.
fn serialisation_error(error: &serde_json::Error) -> Error {
    jsonrpc::internal_error(error.to_string())
}

/// Opens a concrete cluster virtual document from the first command argument.
async fn open_cluster(backend: &LspBackend, arguments: &[Value]) -> LspResult<Option<Value>> {
    let id = arguments
        .first()
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && !id.contains('/'))
        .ok_or_else(|| invalid_params("deslop.lsp.openCluster requires a cluster id"))?;
    let uri = format!("deslop://cluster/{id}");
    show_uri(backend, OPEN_CLUSTER, &uri).await
}

/// Sends `window/showDocument` for a Deslop virtual-document URI.
async fn show_uri(backend: &LspBackend, command: &str, uri: &str) -> LspResult<Option<Value>> {
    let shown = backend
        .client()
        .show_document(ShowDocumentParams {
            uri: parse_uri(uri)?,
            external: Some(false),
            take_focus: Some(true),
            selection: None,
        })
        .await?;
    Ok(Some(
        json!({ (COMMAND_FIELD): command, "uri": uri, "shown": shown }),
    ))
}

/// Returns available embedding models so the client can present a picker.
async fn pick_embedding_model(backend: &LspBackend) -> LspResult<Option<Value>> {
    let models = backend.service().embedding_list_models().await;
    Ok(Some(
        json!({ (COMMAND_FIELD): PICK_EMBEDDING_MODEL, "models": models }),
    ))
}

/// Flips the live incremental-cache flag and reports the new value.
async fn toggle_incremental(backend: &LspBackend) -> LspResult<Option<Value>> {
    let config = {
        let session = backend.service().session();
        let mut guard = session.lock().await;
        guard.toggle_incremental()
    };
    Ok(Some(json!({
        (COMMAND_FIELD): TOGGLE_INCREMENTAL,
        "incremental": config.incremental,
    })))
}

/// Parses a Deslop virtual-document URI for `window/showDocument`.
fn parse_uri(uri: &str) -> LspResult<Uri> {
    uri.parse()
        .map_err(|_| invalid_params("command produced an invalid deslop URI"))
}

/// Builds an `Invalid params` JSON-RPC error with structured data.
fn invalid_params(message: &str) -> Error {
    jsonrpc::invalid_params(message).with_data(Value::String(message.to_owned()))
}

/// Converts live-analysis failures into JSON-RPC internal errors.
fn live_error(error: &LiveError) -> Error {
    let fault = jsonrpc::internal_error(error.to_string());
    match serde_json::to_value(error.to_wire()) {
        Ok(wire) => fault.with_data(wire),
        Err(_) => fault,
    }
}

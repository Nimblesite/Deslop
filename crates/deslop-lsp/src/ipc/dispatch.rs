//! JSON-RPC method routing for the IPC server ([LSP-IPC]).
//!
//! Transport-agnostic: every function here receives parsed JSON and a
//! [`LiveService`] handle; the surrounding connection handling (Unix
//! socket or TCP loopback, [LIVE-IPC-TCP]) lives in [`super`].

use std::{path::Path, sync::Arc};

use deslop_core::live::{
    broadcast_report_changed, ChangeSummary, LiveApi, LiveService, ReportChangedNotification,
};
use serde_json::{json, Value};
use tokio::{runtime::Handle, sync::broadcast};

use crate::jsonrpc::{INTERNAL_ERROR, INVALID_PARAMS, METHOD_NOT_FOUND};

/// JSON-RPC error-object field carrying the numeric code.
const RPC_CODE_KEY: &str = "code";
/// JSON-RPC error-object field carrying the human-readable message.
const RPC_MESSAGE_KEY: &str = "message";
/// Request parameter naming the file a report is scoped to.
const PATH_PARAM: &str = "path";
/// Request parameter naming the cluster id a request is scoped to.
const ID_PARAM: &str = "id";

/// Routes a JSON-RPC method to the appropriate [`LiveService`] call.
pub(super) fn dispatch(
    method: &str,
    params: &Value,
    service: &Arc<LiveService>,
    report_changed: &broadcast::Sender<ReportChangedNotification>,
    handle: &Handle,
) -> Result<Value, Value> {
    check_first_report(method, service)?;
    match method {
        "report/get" => dispatch_report_get(service, handle),
        "report/forFile" => dispatch_report_for_file(params, service, handle),
        "report/forRange" => dispatch_report_for_range(params, service, handle),
        "report/hiddenCount" => dispatch_hidden_count(params, service, handle),
        "cluster/byId" => dispatch_cluster_by_id(params, service, handle),
        "pair/compare" => dispatch_pair_compare(params, service, handle),
        "merge/plan" => dispatch_merge_plan(params, service, handle),
        "session/config" => dispatch_session_config(service, handle),
        "duplicates/findSimilar" => dispatch_find_similar(params, service, handle),
        "embedding/listModels" => dispatch_list_models(service, handle),
        "embedding/setModel" => dispatch_set_model(params, service, handle),
        crate::commands::REFRESH_REPORT => dispatch_refresh_report(service, report_changed, handle),
        _ => Err(rpc_error(METHOD_NOT_FOUND, "method not found")),
    }
}

/// Enforces [LIVE-COLD-START] readiness on report queries while allowing
/// model listing and post-failure `refreshReport` recovery.
fn check_first_report(method: &str, service: &LiveService) -> Result<(), Value> {
    if method == "embedding/listModels" {
        return Ok(());
    }
    match service.first_report_status() {
        None => Err(rpc_error(
            deslop_core::wire_generated::ErrorCode::AnalysisInProgress as i32,
            crate::jsonrpc::FIRST_ANALYSIS_IN_PROGRESS,
        )),
        Some(Err(_)) if method == crate::commands::REFRESH_REPORT => Ok(()),
        Some(Err(message)) => Err(rpc_error(INTERNAL_ERROR, message)),
        Some(Ok(())) => Ok(()),
    }
}

/// Delegates `report/get` to [`LiveApi::report_get`].
fn dispatch_report_get(service: &Arc<LiveService>, handle: &Handle) -> Result<Value, Value> {
    let report = handle.block_on(service.report_get());
    serde_json::to_value(report.as_ref()).map_err(|err| rpc_serialise_error(&err))
}

/// Delegates `report/forFile` to [`LiveApi::report_for_file`].
fn dispatch_report_for_file(
    params: &Value,
    service: &Arc<LiveService>,
    handle: &Handle,
) -> Result<Value, Value> {
    let path = required_str_param(params, PATH_PARAM)?;
    let file_report = handle.block_on(service.report_for_file(Path::new(path)));
    serde_json::to_value(&file_report).map_err(|err| rpc_serialise_error(&err))
}

/// Delegates `report/forRange` to [`LiveApi::report_for_range`].
fn dispatch_report_for_range(
    params: &Value,
    service: &Arc<LiveService>,
    handle: &Handle,
) -> Result<Value, Value> {
    let path = required_str_param(params, PATH_PARAM)?;
    let start_byte = required_u64_param(params, "start_byte")?;
    let end_byte = required_u64_param(params, "end_byte")?;
    let start = usize::try_from(start_byte)
        .map_err(|_| rpc_error(INVALID_PARAMS, "start_byte overflow"))?;
    let end =
        usize::try_from(end_byte).map_err(|_| rpc_error(INVALID_PARAMS, "end_byte overflow"))?;
    let clusters = handle.block_on(service.report_for_range(Path::new(path), start, end));
    serde_json::to_value(&clusters).map_err(|err| rpc_serialise_error(&err))
}

/// Delegates `report/hiddenCount` to [`LiveApi::hidden_count`].
fn dispatch_hidden_count(
    params: &Value,
    service: &Arc<LiveService>,
    handle: &Handle,
) -> Result<Value, Value> {
    let query: deslop_core::wire_generated::HiddenCountParams =
        serde_json::from_value(params.clone())
            .map_err(|error| rpc_error(INVALID_PARAMS, error.to_string()))?;
    let clusters_hidden = handle.block_on(service.hidden_count(&query));
    let result = deslop_core::wire_generated::HiddenCountResult { clusters_hidden };
    serde_json::to_value(result).map_err(|err| rpc_serialise_error(&err))
}

/// Delegates `cluster/byId` to [`LiveApi::cluster_by_id`].
fn dispatch_cluster_by_id(
    params: &Value,
    service: &Arc<LiveService>,
    handle: &Handle,
) -> Result<Value, Value> {
    let id = required_str_param(params, ID_PARAM)?;
    let cluster = handle
        .block_on(service.cluster_by_id(id))
        .map_err(|error| rpc_error(INTERNAL_ERROR, error.to_string()))?;
    serde_json::to_value(&cluster).map_err(|err| rpc_serialise_error(&err))
}

/// Delegates `pair/compare` to [`LiveApi::pair_compare`].
fn dispatch_pair_compare(
    params: &Value,
    service: &Arc<LiveService>,
    handle: &Handle,
) -> Result<Value, Value> {
    let request: deslop_core::report::PairComparisonParams = serde_json::from_value(params.clone())
        .map_err(|error| rpc_error(INVALID_PARAMS, format!("invalid params: {error}")))?;
    let comparison = handle
        .block_on(service.pair_compare(&request))
        .map_err(|error| rpc_error(INTERNAL_ERROR, error.to_string()))?;
    serde_json::to_value(&comparison).map_err(|error| rpc_serialise_error(&error))
}

/// Delegates `merge/plan` to [`LiveApi::merge_plan`]
/// ([AUTOFIX-MERGE-MCP]).
fn dispatch_merge_plan(
    params: &Value,
    service: &Arc<LiveService>,
    handle: &Handle,
) -> Result<Value, Value> {
    let id = required_str_param(params, ID_PARAM)?;
    let plan = handle
        .block_on(service.merge_plan(id))
        .map_err(|error| rpc_error(INTERNAL_ERROR, error.to_string()))?;
    serde_json::to_value(&plan).map_err(|err| rpc_serialise_error(&err))
}

/// Delegates `session/config` to [`LiveApi::session_config`].
fn dispatch_session_config(service: &Arc<LiveService>, handle: &Handle) -> Result<Value, Value> {
    let config = handle.block_on(service.session_config());
    serde_json::to_value(&config).map_err(|err| rpc_serialise_error(&err))
}

/// Delegates `duplicates/findSimilar` to [`LiveService::find_similar`].
fn dispatch_find_similar(
    params: &Value,
    service: &Arc<LiveService>,
    handle: &Handle,
) -> Result<Value, Value> {
    let request: deslop_core::live::FindSimilarRequest = serde_json::from_value(params.clone())
        .map_err(|error| rpc_error(INVALID_PARAMS, format!("invalid params: {error}")))?;
    let result = handle
        .block_on(service.find_similar(&request))
        .map_err(|error| rpc_error(INTERNAL_ERROR, error.to_string()))?;
    serde_json::to_value(&result).map_err(|err| rpc_serialise_error(&err))
}

/// Delegates `embedding/listModels` to [`LiveService::embedding_list_models`].
fn dispatch_list_models(service: &Arc<LiveService>, handle: &Handle) -> Result<Value, Value> {
    let models = handle.block_on(service.embedding_list_models());
    serde_json::to_value(&models).map_err(|err| rpc_serialise_error(&err))
}

/// Delegates `embedding/setModel` to [`LiveService::embedding_set_model`].
///
/// The VSIX reaches this swap through the LSP custom method; MCP clients
/// reach it here. Without this arm the MCP backend can only ever be told
/// "method not found".
fn dispatch_set_model(
    params: &Value,
    service: &Arc<LiveService>,
    handle: &Handle,
) -> Result<Value, Value> {
    let provider_id = required_str_param(params, "provider_id")?;
    let model_id = required_str_param(params, "model_id")?;
    let endpoint = params.get("endpoint").and_then(Value::as_str);
    let provenance = handle
        .block_on(service.embedding_set_model(provider_id, model_id, endpoint))
        .map_err(|error| rpc_error(INTERNAL_ERROR, error.to_string()))?;
    serde_json::to_value(&provenance).map_err(|err| rpc_serialise_error(&err))
}

/// Forces the same full refresh as `workspace/executeCommand`
/// `deslop.lsp.refreshReport`, but over the MCP-facing IPC endpoint.
fn dispatch_refresh_report(
    service: &Arc<LiveService>,
    report_changed: &broadcast::Sender<ReportChangedNotification>,
    handle: &Handle,
) -> Result<Value, Value> {
    handle.block_on(async {
        let outcome = crate::commands::run_full_refresh(service)
            .await
            .map_err(|error| rpc_error(INTERNAL_ERROR, error.to_string()))?;
        let summary = ChangeSummary::from_delta(&outcome.delta);
        if outcome.recovered || !outcome.delta.is_empty() {
            broadcast_report_changed(
                report_changed,
                ReportChangedNotification {
                    generation: outcome.delta.to_generation,
                    summary: summary.clone(),
                },
            );
        }
        Ok(crate::commands::refresh_report_reply(
            outcome.delta.to_generation,
            &summary,
        ))
    })
}

/// Builds the JSON-RPC `-32602` (invalid params) error for a missing field.
fn missing_param_error(key: &str) -> Value {
    rpc_error(INVALID_PARAMS, format!("missing {key}"))
}

/// Builds a JSON-RPC error envelope from its named protocol fields.
fn rpc_error(code: i32, message: impl Into<String>) -> Value {
    json!({
        (RPC_CODE_KEY): code,
        (RPC_MESSAGE_KEY): message.into(),
    })
}

/// Reads a required string parameter `key`, or the standard `-32602` error.
fn required_str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, Value> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| missing_param_error(key))
}

/// Reads a required `u64` parameter `key`, or the standard `-32602` error.
fn required_u64_param(params: &Value, key: &str) -> Result<u64, Value> {
    params
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| missing_param_error(key))
}

/// Maps a serialisation failure to a JSON-RPC internal-error envelope.
fn rpc_serialise_error(err: &serde_json::Error) -> Value {
    rpc_error(INTERNAL_ERROR, err.to_string())
}

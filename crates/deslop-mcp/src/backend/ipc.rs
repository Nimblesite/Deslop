//! IPC client for the LSP's live-analysis endpoint ([MCP-IPC-CLIENT],
//! [MCP-IPC-DISCOVERY]).
//!
//! `find-similar` and `list-embedding-models` cannot be served from the
//! state file alone — they need a live analysis pass. The MCP backend
//! delegates them (and every other read) to the LSP via a single-shot
//! JSON-RPC call over [`deslop_core::live::transport`]: the Unix
//! domain socket `.deslop/cache/deslop.sock` where it exists, or — on
//! Windows, for overlong socket paths, and with `--ipc-transport tcp`
//! — the TCP loopback endpoint published in
//! `.deslop/cache/deslop.port` ([LIVE-IPC-TCP]). When neither endpoint
//! is live, the backend returns [`BackendError::LspNotRunning`] so
//! agents can offer to start the LSP.

use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
};

use deslop_core::live::transport::{self, IpcConnectError, IpcStream};
use serde_json::{json, Value};

use super::{wire, BackendError};

/// Sends one JSON-RPC request to the LSP IPC endpoint and returns the
/// `result` field. Errors with `LspNotRunning` when no endpoint is
/// live so agents can render an actionable hint.
///
/// # Errors
///
/// Returns [`BackendError::LspNotRunning`] when neither the socket nor
/// the TCP discovery record answers, [`BackendError::IpcTransport`]
/// when the response is malformed or the LSP returns a JSON-RPC `error`
/// envelope ([MCP-IPC-TRANSPORT]). A reply from
/// another build, `-32601 method not found` included, is refused as
/// [`BackendError::WireMismatch`] naming both builds and the remedy.
pub fn ipc_call(root: &Path, method: &str, params: &Value) -> Result<Value, BackendError> {
    let stream = connect(root)?;
    call_over(stream, method, params, &transport::socket_path(root))
}

/// Opens a connection to whichever transport the LSP published for
/// `root` ([MCP-IPC-DISCOVERY]). On TCP the token handshake has
/// already happened when this returns.
///
/// # Errors
///
/// [`BackendError::LspNotRunning`] when no endpoint answers;
/// [`BackendError::IpcTransport`] for live-but-broken endpoints.
pub fn connect(root: &Path) -> Result<IpcStream, BackendError> {
    transport::connect(root).map_err(|error| match error {
        IpcConnectError::NotRunning { socket_path, .. } => {
            BackendError::LspNotRunning { socket_path }
        }
        other => BackendError::IpcTransport(format!(
            "ipc connect failed for {}: {other}",
            root.display()
        )),
    })
}

/// Writes the request frame, reads one line back, and decodes the
/// JSON-RPC envelope.
fn call_over(
    mut stream: IpcStream,
    method: &str,
    params: &Value,
    endpoint: &Path,
) -> Result<Value, BackendError> {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    });
    let mut payload = serde_json::to_vec(&request)
        .map_err(|err| BackendError::IpcTransport(format!("ipc serialize: {err}")))?;
    payload.push(b'\n');
    stream
        .write_all(&payload)
        .map_err(|err| BackendError::IpcTransport(format!("ipc write: {err}")))?;
    stream
        .flush()
        .map_err(|err| BackendError::IpcTransport(format!("ipc flush: {err}")))?;
    let mut line = String::new();
    let _bytes = BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|err| BackendError::IpcTransport(format!("ipc read: {err}")))?;
    decode_response(&line, method, endpoint)
}

/// Parses the JSON-RPC response envelope, refusing one from another build
/// before anything in it is read ([MCP-IPC-WIRE-MISMATCH]). A method the
/// LSP does not know can then only mean another build, which the stamp
/// has already refused by name, `-32601` included.
///
/// The `result` is moved out of the envelope, never copied: a whole
/// report is tens of megabytes as a JSON tree, and a copy made while the
/// envelope and the raw line are still alive tripled the peak of every
/// call ([MCP-IPC-TRANSPORT]).
fn decode_response(line: &str, method: &str, endpoint: &Path) -> Result<Value, BackendError> {
    let mut response: Value = serde_json::from_str(line.trim())
        .map_err(|err| BackendError::IpcTransport(format!("ipc response not valid JSON: {err}")))?;
    wire::refuse_foreign_envelope(method, endpoint, &response)?;
    if let Some(error) = response.get("error") {
        let pending = deslop_core::wire_generated::ErrorCode::AnalysisInProgress as i32;
        if error.get("code").and_then(Value::as_i64) == Some(i64::from(pending)) {
            if let Some(message) = error.get("message").and_then(Value::as_str) {
                return Err(BackendError::AnalysisInProgress(message.to_owned()));
            }
        }
        return Err(BackendError::IpcTransport(format!(
            "ipc rpc error: {error}"
        )));
    }
    response
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| BackendError::IpcTransport("ipc response missing result".to_owned()))
}

#[cfg(test)]
mod tests;

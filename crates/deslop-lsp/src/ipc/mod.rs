//! IPC server for the MCP bridge ([LSP-IPC], [LIVE-IPC-SOCKET],
//! [LIVE-IPC-TCP]).
//!
//! The LSP exposes the live in-memory analysis state to the MCP server
//! through [`deslop_core::live::transport`]: a Unix domain socket at
//! `.deslop/cache/deslop.sock` by default, or TCP loopback (published
//! in `.deslop/cache/deslop.port`) on Windows and under
//! `--ipc-transport tcp` ([MCP-IPC-CLIENT]). No on-disk cache is
//! involved on the read path. Methods served:
//!
//! Single-shot reads (one request → one response, connection closes):
//! - `report/get`, `report/forFile`, `report/forRange`,
//!   `cluster/byId`, `session/config`
//!
//! Single-shot compute:
//! - `duplicates/findSimilar`, `embedding/listModels`,
//!   `deslop.lsp.refreshReport`
//!
//! Long-lived subscription:
//! - `report/subscribe` — connection stays open; the server writes one
//!   JSON-RPC notification frame per generation bump until the client
//!   disconnects. A disconnect releases the subscription at once, not
//!   at the next generation.
//!
//! Protocol: line-delimited JSON-RPC 2.0. TCP clients prepend one
//! token line (from the discovery record), verified before any
//! JSON-RPC is read.

mod dispatch;

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use deslop_core::live::{
    transport::{authenticate, IpcConnection, IpcMode, IpcServerListener, IpcStream},
    LiveService, ReportChangedNotification,
};
use serde_json::{json, Value};
use tokio::{
    runtime::Handle,
    sync::{broadcast, oneshot},
};

#[cfg(test)]
mod tests;

/// Envelope field declaring the JSON-RPC protocol version.
const JSON_RPC_FIELD: &str = "jsonrpc";
/// The only JSON-RPC protocol version this transport speaks.
const JSON_RPC_VERSION: &str = "2.0";
/// Envelope field carrying a request's correlation id.
const ID_FIELD: &str = "id";
/// [MCP-IPC-WIRE-MISMATCH] Envelope field stamping every reply with the
/// version of the build that produced it, so a client from another build
/// refuses the reply by name before reading a field of it.
const PRODUCER_FIELD: &str = "tool_version";
/// [MCP-IPC-WIRE-MISMATCH] Envelope field naming the `deslop-mcp` that
/// ships beside this `deslop-lsp`, so a client from another build can tell
/// the agent exactly which binary to register (gh #584).
const BUNDLED_MCP_FIELD: &str = "deslop_mcp";
/// The bundled MCP binary's file name on this platform.
const BUNDLED_MCP_NAME: &str = if cfg!(windows) {
    "deslop-mcp.exe"
} else {
    "deslop-mcp"
};

/// IPC server bound under the workspace's `.deslop/cache`.
///
/// Dropping this value removes the endpoint artifacts (socket file or
/// TCP discovery record) from the filesystem.
#[derive(Debug)]
pub struct IpcServer {
    /// Endpoint artifacts removed on drop.
    cleanup_paths: Vec<PathBuf>,
}

impl IpcServer {
    /// Binds the requested transport and starts the accept loop on a
    /// background thread.
    ///
    /// `report_changed` is the scheduler's broadcast sender; the
    /// `report/subscribe` arm calls `subscribe()` on it once per
    /// long-lived subscriber connection.
    ///
    /// # Errors
    ///
    /// Returns [`std::io::Error`] when the cache directory cannot be
    /// created or the endpoint bind fails.
    pub fn start(
        root: &Path,
        transport: IpcMode,
        service: Arc<LiveService>,
        report_changed: broadcast::Sender<ReportChangedNotification>,
    ) -> Result<Self, std::io::Error> {
        let listener = IpcServerListener::bind(root, transport)?;
        let server = Self {
            cleanup_paths: listener.cleanup_paths(root),
        };
        // Capture the tokio handle here — IpcServer::start is called from
        // the tokio runtime. The accept/connection threads are plain OS
        // threads and Handle::try_current() would fail inside them.
        let handle = Handle::current();
        spawn_accept_loop(listener, service, report_changed, handle);
        Ok(server)
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        for path in &self.cleanup_paths {
            let _removed = std::fs::remove_file(path);
            tracing::debug!(path = %path.display(), "ipc_endpoint_removed");
        }
    }
}

/// Spawns the accept loop on a dedicated thread. The thread exits when
/// the listener is closed (server shutdown).
fn spawn_accept_loop(
    listener: IpcServerListener,
    service: Arc<LiveService>,
    report_changed: broadcast::Sender<ReportChangedNotification>,
    handle: Handle,
) {
    let _thread = std::thread::spawn(move || loop {
        match listener.accept() {
            Ok(connection) => spawn_connection(
                connection,
                Arc::clone(&service),
                report_changed.clone(),
                handle.clone(),
            ),
            Err(error) => {
                tracing::warn!(%error, "ipc_accept_error");
                break;
            }
        }
    });
}

/// Spawns a thread to handle a single client connection.
fn spawn_connection(
    connection: IpcConnection,
    service: Arc<LiveService>,
    report_changed: broadcast::Sender<ReportChangedNotification>,
    handle: Handle,
) {
    let _thread = std::thread::spawn(move || {
        handle_connection(connection, &service, &report_changed, &handle);
    });
}

/// Verifies the transport token (TCP only), reads one JSON-RPC line
/// from the client, then either runs a single-shot dispatch (write
/// response, close) or — for `report/subscribe` — keeps the connection
/// open and forwards broadcast notifications until the client
/// disconnects.
fn handle_connection(
    connection: IpcConnection,
    service: &Arc<LiveService>,
    report_changed: &broadcast::Sender<ReportChangedNotification>,
    handle: &Handle,
) {
    let IpcConnection {
        stream,
        expected_token,
    } = connection;
    let Some((mut writer, mut reader)) = split_stream(stream) else {
        return;
    };
    if !authenticate(&mut reader, expected_token.as_deref()) {
        let _closed = writer.shutdown(std::net::Shutdown::Write);
        return;
    }
    let Some(request) = read_request(&mut reader, &mut writer) else {
        return;
    };
    let channels = Channels {
        service,
        report_changed,
        handle,
    };
    respond(&request, &mut writer, reader, &channels);
}

/// What a connection's response reads: the live service, the
/// `report/changed` fan-out and the runtime both are driven on.
struct Channels<'conn> {
    /// The live analysis service.
    service: &'conn Arc<LiveService>,
    /// `report/changed` broadcaster a subscription attaches to.
    report_changed: &'conn broadcast::Sender<ReportChangedNotification>,
    /// Runtime the blocking connection thread drives futures on.
    handle: &'conn Handle,
}

/// Clones the connection into a write half and a buffered read half.
fn split_stream(stream: IpcStream) -> Option<(IpcStream, BufReader<IpcStream>)> {
    match stream.try_clone() {
        Ok(writer) => Some((writer, BufReader::new(stream))),
        Err(error) => {
            tracing::warn!(%error, "ipc_stream_clone_failed");
            None
        }
    }
}

/// Reads and parses one JSON-RPC request line. Answers a parse-error
/// frame and returns `None` when the payload is not valid JSON.
fn read_request(reader: &mut BufReader<IpcStream>, writer: &mut IpcStream) -> Option<Value> {
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return None;
    }
    if let Ok(value) = serde_json::from_str(line.trim()) {
        Some(value)
    } else {
        let _written = write_frame(writer, &parse_error());
        None
    }
}

/// Routes a parsed request to the subscribe loop or single-shot
/// dispatch and writes the response frame.
fn respond(
    request: &Value,
    writer: &mut IpcStream,
    reader: BufReader<IpcStream>,
    channels: &Channels<'_>,
) {
    let id = request.get(ID_FIELD).cloned().unwrap_or(Value::Null);
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    if method == "report/subscribe" {
        run_subscribe_loop(writer, reader, &id, channels);
        return;
    }
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let result = dispatch::dispatch(method, &params, channels.service, channels.handle);
    let response = json_rpc_response(&id, result);
    let _written = write_frame(writer, &response);
}

/// Long-lived broadcast forwarder. Sends one JSON-RPC notification
/// frame per [`ReportChangedNotification`] received. The ack frame
/// carries the current generation so the subscriber can sync its
/// own counter without a follow-up IPC call ([MCP-IPC-CLIENT]).
/// Returns when the client disconnects or the broadcast channel
/// closes, then closes the socket so the departure watch ends too.
fn run_subscribe_loop(
    writer: &mut IpcStream,
    reader: BufReader<IpcStream>,
    id: &Value,
    channels: &Channels<'_>,
) {
    let initial_generation = channels.handle.block_on(async {
        let session = channels.service.session();
        let guard = session.lock().await;
        guard.generation()
    });
    let ack = json_rpc_response(
        id,
        Ok(json!({"subscribed": true, "generation": initial_generation})),
    );
    if write_frame(writer, &ack).is_ok() {
        let departed = watch_departure(reader, channels.handle);
        forward_until_departed(writer, departed, channels);
    }
    let _closed = writer.shutdown(std::net::Shutdown::Both);
}

/// [LIVE-IPC-SOCKET] Resolves once the client closes its end. A
/// subscriber sends nothing after its request, so draining the read
/// half until EOF is how its departure is seen without waiting for a
/// frame to fail to write.
fn watch_departure(mut reader: BufReader<IpcStream>, handle: &Handle) -> oneshot::Receiver<()> {
    let (departed, departure) = oneshot::channel();
    let _watch = handle.spawn_blocking(move || {
        let _drained = std::io::copy(&mut reader, &mut std::io::sink());
        let _sent = departed.send(());
    });
    departure
}

/// Forwards `report/changed` frames until the client departs, a frame
/// fails to write, or the broadcast channel closes.
fn forward_until_departed(
    writer: &mut IpcStream,
    mut departure: oneshot::Receiver<()>,
    channels: &Channels<'_>,
) {
    let mut receiver = channels.report_changed.subscribe();
    while let Some(next) = channels.handle.block_on(async {
        tokio::select! {
            _gone = &mut departure => None,
            next = receiver.recv() => Some(next),
        }
    }) {
        if !forward(writer, next) {
            return;
        }
    }
    tracing::debug!("ipc_subscribe_client_disconnected");
}

/// Writes one received notification; `false` ends the subscription.
fn forward(
    writer: &mut IpcStream,
    next: Result<ReportChangedNotification, broadcast::error::RecvError>,
) -> bool {
    match next {
        Ok(notification) => {
            let written = write_frame(writer, &subscribe_notification_frame(&notification));
            written.is_ok()
        }
        Err(broadcast::error::RecvError::Closed) => false,
        Err(broadcast::error::RecvError::Lagged(skipped)) => {
            tracing::warn!(skipped, "ipc_subscribe_lagged");
            true
        }
    }
}

/// Writes one line-delimited JSON frame to the client.
fn write_frame(stream: &mut IpcStream, value: &Value) -> std::io::Result<()> {
    let mut payload = serde_json::to_vec(value).unwrap_or_default();
    payload.push(b'\n');
    stream.write_all(&payload)
}

/// Wraps a [`ReportChangedNotification`] in a JSON-RPC notification
/// envelope (no `id`).
fn subscribe_notification_frame(notification: &ReportChangedNotification) -> Value {
    json!({
        (JSON_RPC_FIELD): JSON_RPC_VERSION,
        "method": "report/changed",
        "params": notification,
    })
}

/// Wraps a `Result<Value, Value>` into a JSON-RPC 2.0 response envelope.
fn json_rpc_response(id: &Value, result: Result<Value, Value>) -> Value {
    let (key, payload) = match result {
        Ok(value) => ("result", value),
        Err(error) => ("error", error),
    };
    json!({
        (JSON_RPC_FIELD): JSON_RPC_VERSION,
        (ID_FIELD): id,
        (PRODUCER_FIELD): deslop_core::version(),
        (BUNDLED_MCP_FIELD): bundled_mcp_path(),
        (key): payload,
    })
}

/// The `deslop-mcp` beside this binary, as every bundle installs them, or
/// null when this binary's own path cannot be read.
fn bundled_mcp_path() -> Value {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(BUNDLED_MCP_NAME)))
        .map_or(Value::Null, |path| {
            Value::String(path.display().to_string())
        })
}

/// Returns a JSON-RPC parse-error response (id unknown).
fn parse_error() -> Value {
    json!({
        (JSON_RPC_FIELD): JSON_RPC_VERSION,
        (ID_FIELD): Value::Null,
        (PRODUCER_FIELD): deslop_core::version(),
        "error": {"code": -32700, "message": "parse error"},
    })
}

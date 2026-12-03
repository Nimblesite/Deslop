//! Server → client notification helpers ([MCP-NOTIFICATIONS]).
//!
//! Implements the two notifications the MCP server pushes whenever the
//! analysis report changes:
//! - `notifications/resources/updated` — standard MCP; clients that
//!   called `resources/subscribe` on `deslop://report` get re-notified.
//! - `notifications/deslop/reportChanged` — custom; mirrors the LSP
//!   `deslop/reportChanged` notification so any listener can react
//!   without polling tool calls.
//!
//! When both frames are sent, they arrive back-to-back under one lock.

use std::{
    fmt,
    io::{self, Write},
    sync::{Arc, Mutex, MutexGuard},
};

use serde_json::{json, Value};

use crate::{protocol::JSONRPC_VERSION, resources::REPORT_URI};

/// Cloneable handle for pushing JSON-RPC notifications to the client.
///
/// Responses and notifications share a writer and subscription state so
/// a report update cannot overtake the reply that changes the subscription.
#[derive(Clone)]
pub struct NotificationSender(Arc<Mutex<ClientOutput>>);

impl fmt::Debug for NotificationSender {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NotificationSender")
            .finish_non_exhaustive()
    }
}

/// Output and subscription for a single MCP connection.
struct ClientOutput {
    /// Destination for JSON-RPC frames.
    writer: Box<dyn Write + Send>,
    /// Whether this connection requested standard updates for the report.
    report_subscribed: bool,
}

impl NotificationSender {
    /// Starts a connection with its report subscription off.
    pub(crate) fn new(writer: impl Write + Send + 'static) -> Self {
        Self(Arc::new(Mutex::new(ClientOutput {
            writer: Box::new(writer),
            report_subscribed: false,
        })))
    }

    /// Locks the connection's output; a poisoned lock is an I/O error.
    fn output(&self) -> io::Result<MutexGuard<'_, ClientOutput>> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("mcp stdout mutex poisoned"))
    }

    /// Flushes the reply before applying its subscription change under the same lock.
    pub(crate) fn write_response(
        &self,
        bytes: &[u8],
        subscription: Option<bool>,
    ) -> io::Result<()> {
        let mut output = self.output()?;
        output.writer.write_all(bytes)?;
        output.writer.flush()?;
        if let Some(subscribed) = subscription {
            output.report_subscribed = subscribed;
        }
        drop(output);
        Ok(())
    }
}

/// MCP standard resource-updated notification method.
const METHOD_RESOURCES_UPDATED: &str = "notifications/resources/updated";

/// Custom report-changed notification (mirrors LSP `deslop/reportChanged`).
const METHOD_REPORT_CHANGED: &str = "notifications/deslop/reportChanged";

/// Pushes the custom report change and, for subscribers, the standard update.
/// A failed write is logged: a client that stopped reading must not stop
/// the analysis thread that reports to it.
pub(crate) fn push_report_changed(sender: &NotificationSender, generation: u64) {
    if let Err(error) = write_report_changed(sender, generation) {
        tracing::warn!(%error, generation, "failed to push report change");
    }
}

/// Writes the report-change frames under one lock.
fn write_report_changed(sender: &NotificationSender, generation: u64) -> io::Result<()> {
    let mut output = sender.output()?;
    if output.report_subscribed {
        write_notification(
            &mut *output.writer,
            METHOD_RESOURCES_UPDATED,
            &json!({ "uri": REPORT_URI }),
        )?;
    }
    write_notification(
        &mut *output.writer,
        METHOD_REPORT_CHANGED,
        &json!({ "generation": generation }),
    )
}

/// Writes one JSON-RPC notification frame.
fn write_notification(writer: &mut dyn Write, method: &str, params: &Value) -> io::Result<()> {
    write_frame(
        writer,
        &json!({ "jsonrpc": JSONRPC_VERSION, "method": method, "params": params }),
    )
}

/// Serialises `value` as a newline-terminated JSON frame and flushes `writer`.
fn write_frame(writer: &mut dyn Write, value: &Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    writer.write_all(&bytes)?;
    writer.flush()
}

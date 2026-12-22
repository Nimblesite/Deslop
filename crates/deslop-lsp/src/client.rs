//! The handle handlers use to talk back to the editor ([LSP-TRANSPORT]).
//!
//! Everything the server sends — notifications, its own requests, and the
//! answers to the editor's requests — goes through one bounded outbox, so an
//! editor that stops reading holds the server back instead of growing a queue
//! ([LIVE-OPEN-BUFFERS]).

use std::sync::Arc;

use lsp_types::{
    notification::{LogMessage, Notification, PublishDiagnostics, ShowMessage},
    request::{Request, ShowDocument, WorkspaceDiagnosticRefresh},
    Diagnostic, LogMessageParams, MessageType, PublishDiagnosticsParams, ShowDocumentParams,
    ShowMessageParams, Uri,
};
use lspkit_server::{Message, RequestId};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::jsonrpc::{internal_error, not_initialized, LspResult};

mod pending;
mod phase;

use pending::PendingReplies;
pub(crate) use phase::{Phase, PhaseCell};

/// Fault message for a request that has no editor left to answer it.
pub(crate) const CONNECTION_CLOSED: &str = "editor connection closed";

/// Frames the outbox holds before a sender waits for the editor to read.
pub const OUTBOX_CAPACITY: usize = 16;

/// One frame queued for the editor, optionally paired with a lifecycle phase
/// that takes effect as the frame is dequeued for writing so no server-pushed
/// notification can overtake `initialize`'s response ([LSP-TRANSPORT-DISPATCH]).
#[derive(Debug)]
pub(crate) struct Outbound {
    /// Wire frame to write.
    pub(crate) message: Message,
    /// Lifecycle transition applied right before `message` leaves the server.
    pub(crate) next_phase: Option<Phase>,
}

/// Cloneable handle onto one editor connection.
#[derive(Debug, Clone)]
pub struct Client {
    /// Shared connection state.
    inner: Arc<ClientInner>,
}

/// State shared by every clone of a [`Client`].
#[derive(Debug)]
struct ClientInner {
    /// Bounded queue of boxed frames waiting to be written to the editor.
    /// Boxing keeps Tokio's 32-slot channel blocks to pointer size instead of
    /// retaining ~7 KiB of idle `Message` slots per burst
    /// ([LIVE-SCHEDULER-HEAP-STEADY]).
    outbox: mpsc::Sender<Box<Outbound>>,
    /// Requests this server sent that the editor has not answered yet.
    replies: PendingReplies,
    /// Lifecycle phase, shared with the session that advances it.
    phase: Arc<PhaseCell>,
}

impl Client {
    /// A client writing to a fresh outbox; returns the outbox's reading end.
    pub(crate) fn open(phase: Arc<PhaseCell>) -> (Self, mpsc::Receiver<Box<Outbound>>) {
        let (outbox, frames) = mpsc::channel(OUTBOX_CAPACITY);
        let inner = ClientInner {
            outbox,
            replies: PendingReplies::default(),
            phase,
        };
        (
            Self {
                inner: Arc::new(inner),
            },
            frames,
        )
    }

    /// Queues one frame, waiting while the outbox is full. False when the
    /// outbox is closed: the editor has gone and the frame has no reader.
    pub(crate) async fn send(&self, message: Message) -> bool {
        self.send_outbound(Outbound {
            message,
            next_phase: None,
        })
        .await
    }

    /// Queues one outbound frame along with any lifecycle transition it carries.
    pub(crate) async fn send_outbound(&self, outbound: Outbound) -> bool {
        let queued = self.inner.outbox.send(Box::new(outbound)).await.is_ok();
        if !queued {
            tracing::debug!("editor connection closed; outbound frame dropped");
        }
        queued
    }

    /// Applies a deferred lifecycle transition carried by an [`Outbound`] frame.
    pub(crate) fn apply_phase(&self, next_phase: Option<Phase>) {
        if let Some(phase) = next_phase {
            self.inner.phase.set(phase);
        }
    }

    /// Sends notification `N` once the session is initialised; the base
    /// protocol forbids anything but messages and logs before that.
    pub async fn send_notification<N>(&self, params: N::Params)
    where
        N: Notification,
        N::Params: Serialize,
    {
        if self.inner.phase.get().accepts_work() {
            self.notify_unchecked::<N>(params).await;
        } else {
            tracing::debug!(method = N::METHOD, "notification dropped before initialize");
        }
    }

    /// Sends notification `N` in any lifecycle phase.
    async fn notify_unchecked<N>(&self, params: N::Params)
    where
        N: Notification,
        N::Params: Serialize,
    {
        match serde_json::to_value(params) {
            Ok(params) => {
                let _queued = self.send(Message::notification(N::METHOD, params)).await;
            }
            Err(error) => {
                tracing::error!(method = N::METHOD, %error, "notification not serialised");
            }
        }
    }

    /// `window/showMessage`.
    pub async fn show_message(&self, typ: MessageType, message: impl Into<String>) {
        self.message::<ShowMessage>(typ, message, |typ, message| ShowMessageParams {
            typ,
            message,
        })
        .await;
    }

    /// `window/logMessage`.
    pub async fn log_message(&self, typ: MessageType, message: impl Into<String>) {
        self.message::<LogMessage>(typ, message, |typ, message| LogMessageParams {
            typ,
            message,
        })
        .await;
    }

    /// Sends the window message `N` in any lifecycle phase, `params`
    /// building its payload from the type and text.
    async fn message<N>(
        &self,
        typ: MessageType,
        message: impl Into<String>,
        params: impl FnOnce(MessageType, String) -> N::Params,
    ) where
        N: Notification,
        N::Params: Serialize,
    {
        self.notify_unchecked::<N>(params(typ, message.into()))
            .await;
    }

    /// `textDocument/publishDiagnostics`.
    pub async fn publish_diagnostics(
        &self,
        uri: Uri,
        diagnostics: Vec<Diagnostic>,
        version: Option<i32>,
    ) {
        let params = PublishDiagnosticsParams {
            uri,
            diagnostics,
            version,
        };
        self.send_notification::<PublishDiagnostics>(params).await;
    }

    /// `window/showDocument`; resolves to whether the editor showed it.
    ///
    /// # Errors
    ///
    /// Returns the editor's error, or a fault when the session is not
    /// initialised or the connection closed before the answer.
    pub async fn show_document(&self, params: ShowDocumentParams) -> LspResult<bool> {
        let shown = self.send_request::<ShowDocument>(params).await?;
        Ok(shown.success)
    }

    /// `workspace/diagnostic/refresh`. The answer carries nothing, so
    /// nothing waits for it: an editor slow to answer cannot hold back the
    /// notifications queued behind the handler that asked
    /// ([LSP-TRANSPORT-DISPATCH]).
    pub async fn workspace_diagnostic_refresh(&self) {
        if !self.inner.phase.get().accepts_work() {
            return;
        }
        let id = self.inner.replies.unawaited_id();
        let request = outbound_request(id, WorkspaceDiagnosticRefresh::METHOD, Value::Null);
        let _queued = self.send(request).await;
    }

    /// Sends request `R` and waits for the editor's answer. Abandoning the
    /// wait forgets the request, so an unanswered one holds nothing
    /// ([LSPKIT-ADOPT-LEAKS]).
    async fn send_request<R>(&self, params: R::Params) -> LspResult<R::Result>
    where
        R: Request,
        R::Params: Serialize,
        R::Result: serde::de::DeserializeOwned,
    {
        if !self.inner.phase.get().accepts_work() {
            return Err(not_initialized());
        }
        let params = serde_json::to_value(params).map_err(|e| internal_error(e.to_string()))?;
        let (id, reply) = self.inner.replies.register();
        if !self.send(outbound_request(id, R::METHOD, params)).await {
            return Err(internal_error(CONNECTION_CLOSED));
        }
        let value = reply.await?;
        serde_json::from_value(value).map_err(|e| internal_error(e.to_string()))
    }

    /// Hands the editor's answer to the request waiting for it. An answer
    /// nobody waits for is dropped.
    pub(crate) fn resolve(&self, message: Message) {
        let Some(id) = message.id else { return };
        let outcome = match message.error {
            Some(error) => Err(error),
            None => Ok(message.result.unwrap_or(Value::Null)),
        };
        self.inner.replies.resolve(&id, outcome);
    }

    /// Requests sent to the editor and still unanswered.
    #[must_use]
    pub fn pending_requests(&self) -> usize {
        self.inner.replies.len()
    }
}

/// A request frame; a method that takes nothing carries no `params`
/// member, since JSON-RPC allows only an object or an array there.
fn outbound_request(id: RequestId, method: &str, params: Value) -> Message {
    let mut request = Message::request(id, method, Value::Null);
    request.params = (!params.is_null()).then_some(params);
    request
}

#[cfg(test)]
mod tests;

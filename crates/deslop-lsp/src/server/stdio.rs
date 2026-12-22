//! The read loop of one framed connection ([LSP-TRANSPORT], [LSP-LIFECYCLE]).
//!
//! Reading never waits on analysis: a request runs on its own task and a
//! notification is queued for one ordered worker, so `exit`, a cancellation
//! or the end of the stream is seen the moment it arrives. Both queues are
//! bounded, so an editor that stops reading its own pipe stops being read
//! ([LIVE-OPEN-BUFFERS]).

use std::sync::Arc;

use lsp_types::{
    notification::{DidChangeTextDocument, Notification as _},
    DidChangeTextDocumentParams, TextDocumentContentChangeEvent, VersionedTextDocumentIdentifier,
};
use lspkit_server::{jsonrpc::read_message, FramingError, Message, MessageWriter};
use serde_json::Value;
use tokio::{
    io::{AsyncRead, AsyncWrite, BufReader},
    sync::{mpsc, watch},
    task::JoinSet,
};

use super::{ClientSocket, ServeEnd, Session, EXIT_METHOD};
use crate::client::{Client, Outbound, Phase};

/// The base-protocol notification that cancels a request in flight.
const CANCEL_METHOD: &str = "$/cancelRequest";

/// Notifications held for the ordered worker before reading waits.
const INBOUND_CAPACITY: usize = 16;

/// One notification waiting for the ordered worker.
type Queued = (String, Value);

/// The loop's working state.
struct Link {
    /// The session being served.
    session: Arc<Session>,
    /// Queue feeding the ordered notification worker.
    notifications: mpsc::Sender<Queued>,
    /// Requests in flight; dropping the set aborts them.
    requests: JoinSet<()>,
    /// Notifications queued so far.
    queued: u64,
    /// Notifications the worker has finished, for requests to wait on.
    handled: watch::Receiver<u64>,
}

/// Serves `session` over `reader`/`writer` until the client says `exit` or
/// goes away. Work still running when it ends is dropped, not awaited: after
/// either ending nobody is left to read its result ([LSP-LIFECYCLE]).
pub(super) async fn serve<R, W>(
    session: Session,
    socket: ClientSocket,
    reader: R,
    writer: W,
) -> ServeEnd
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let session = Arc::new(session);
    let pump = tokio::spawn(pump(
        socket.frames,
        session.client.clone(),
        MessageWriter::new(writer),
    ));
    let (notifications, queue) = mpsc::channel(INBOUND_CAPACITY);
    let (progress, handled) = watch::channel(0);
    let worker = tokio::spawn(run_notifications(Arc::clone(&session), queue, progress));
    let mut link = Link {
        session: Arc::clone(&session),
        notifications,
        requests: JoinSet::new(),
        queued: 0,
        handled,
    };
    let end = link.read(BufReader::new(reader)).await;
    session.dispatcher.cancel_all();
    worker.abort();
    pump.abort();
    end
}

/// Writes every queued frame; stops for good once the editor's pipe fails.
async fn pump<W>(
    mut frames: mpsc::Receiver<Box<Outbound>>,
    client: Client,
    writer: MessageWriter<W>,
) where
    W: AsyncWrite + Unpin + Send,
{
    while let Some(frame) = frames.recv().await {
        client.apply_phase(frame.next_phase);
        if let Err(error) = writer.write_message(&frame.message).await {
            tracing::warn!(%error, "editor stopped accepting output");
            return;
        }
    }
}

/// Notification ready for dispatch, either raw or already merged from a
/// queued same-document `didChange` burst ([LSP-TRANSPORT-DISPATCH]).
enum DispatchedNotification {
    /// Single notification dispatched through `routes::notify`.
    Raw(String, Value),
    /// Coalesced `textDocument/didChange` payload dispatched directly.
    CoalescedDidChange(DidChangeTextDocumentParams),
}

/// Runs notifications one at a time, in the order they were read, coalescing
/// consecutive queued `didChange` notifications for the same document URI
/// ([LSP-TRANSPORT-DISPATCH]).
async fn run_notifications(
    session: Arc<Session>,
    mut queue: mpsc::Receiver<Queued>,
    progress: watch::Sender<u64>,
) {
    let mut pending = None;
    while let Some((method, params)) = next_queued(&mut pending, &mut queue).await {
        let (work, absorbed) = coalesce_notification(method, params, &mut pending, &mut queue);
        match work {
            DispatchedNotification::Raw(method, params) => {
                super::routes::notify(&session.backend, &method, params).await;
            }
            DispatchedNotification::CoalescedDidChange(params) => {
                session.backend.did_change(params).await;
            }
        }
        progress.send_modify(|handled| *handled = handled.saturating_add(absorbed));
    }
}

/// Returns a stashed lookahead notification before awaiting the inbound queue.
async fn next_queued(
    pending: &mut Option<Queued>,
    queue: &mut mpsc::Receiver<Queued>,
) -> Option<Queued> {
    if let Some(item) = pending.take() {
        return Some(item);
    }
    queue.recv().await
}

/// Extracts the document URI from a `textDocument/didChange` JSON payload.
fn did_change_uri(params: &Value) -> Option<&str> {
    params.get("textDocument")?.get("uri")?.as_str()
}

/// Drains consecutive queued `didChange` notifications for `uri`, stashing the
/// first non-matching or malformed notification in `pending`.
fn drain_same_doc_changes(
    uri: &str,
    queue: &mut mpsc::Receiver<Queued>,
    pending: &mut Option<Queued>,
) -> Vec<(i32, Vec<TextDocumentContentChangeEvent>)> {
    let mut follow_ups = Vec::new();
    // The first frame already occupies one slot. A concurrent producer may refill
    // the channel on every receive, so emptiness alone cannot bound this batch.
    for _ in 1..INBOUND_CAPACITY {
        let Ok(next) = queue.try_recv() else { break };
        let same_doc =
            next.0 == DidChangeTextDocument::METHOD && did_change_uri(&next.1) == Some(uri);
        if !same_doc {
            *pending = Some(next);
            break;
        }
        let parsed = serde_json::from_value::<DidChangeTextDocumentParams>(next.1.clone());
        if let Ok(parsed) = parsed {
            follow_ups.push((parsed.text_document.version, parsed.content_changes));
        } else {
            *pending = Some(next);
            break;
        }
    }
    follow_ups
}

/// Coalesces consecutive queued `textDocument/didChange` notifications for the
/// same document URI using the Kani-verified
/// [`deslop_core::live::coalesce_same_doc_changes`] kernel.
fn coalesce_notification(
    method: String,
    params: Value,
    pending: &mut Option<Queued>,
    queue: &mut mpsc::Receiver<Queued>,
) -> (DispatchedNotification, u64) {
    if method != DidChangeTextDocument::METHOD {
        return (DispatchedNotification::Raw(method, params), 1);
    }
    let Ok(first) = serde_json::from_value::<DidChangeTextDocumentParams>(params.clone()) else {
        return (DispatchedNotification::Raw(method, params), 1);
    };
    let follow_ups = drain_same_doc_changes(first.text_document.uri.as_str(), queue, pending);
    if follow_ups.is_empty() {
        return (DispatchedNotification::CoalescedDidChange(first), 1);
    }
    merge_did_change(first, follow_ups)
}

/// Folds a same-document `didChange` burst into one minimal payload.
fn merge_did_change(
    first: DidChangeTextDocumentParams,
    follow_ups: Vec<(i32, Vec<TextDocumentContentChangeEvent>)>,
) -> (DispatchedNotification, u64) {
    let merged = deslop_core::live::coalesce_same_doc_changes(
        first.text_document.version,
        first.content_changes,
        follow_ups,
        |change| change.range.is_none(),
    );
    let absorbed = u64::try_from(merged.absorbed).unwrap_or(u64::MAX);
    tracing::debug!(
        absorbed,
        version = merged.version,
        "coalesced queued didChange burst"
    );
    let params = DidChangeTextDocumentParams {
        text_document: VersionedTextDocumentIdentifier {
            uri: first.text_document.uri,
            version: merged.version,
        },
        content_changes: merged.changes,
    };
    (DispatchedNotification::CoalescedDidChange(params), absorbed)
}

impl Link {
    /// Reads frames until one ends the session or the stream closes.
    async fn read<R: AsyncRead + Unpin>(&mut self, mut reader: BufReader<R>) -> ServeEnd {
        loop {
            let read = read_message(&mut reader).await;
            match read {
                Ok(message) => {
                    let accepted = self.accept(message).await;
                    if let Some(end) = accepted {
                        return end;
                    }
                }
                // [LSP-TRANSPORT-DISPATCH] An oversized body was discarded, so
                // the next frame is readable and the session keeps serving.
                Err(
                    error @ (FramingError::BadJson(_)
                    | FramingError::BadHeader(..)
                    | FramingError::FrameTooLarge { .. }),
                ) => {
                    tracing::warn!(%error, "malformed frame ignored");
                }
                Err(error) => return closed(&error),
            }
        }
    }

    /// Routes one frame; `Some` when it ends the session.
    async fn accept(&mut self, message: Message) -> Option<ServeEnd> {
        while self.requests.try_join_next().is_some() {}
        match (message.id.clone(), message.method.clone()) {
            (Some(id), Some(method)) => {
                let answer = self.session.answer(id, &method, message.params);
                let behind = self.notifications_before(&method);
                self.spawn(answer, behind);
            }
            (None, Some(method)) => return self.notification(method, message.params).await,
            (Some(_), None) => self.session.client.resolve(message),
            (None, None) => tracing::debug!("frame with neither id nor method ignored"),
        }
        None
    }

    /// How many notifications a request for `method` waits behind: all that
    /// were read before it, so a report asked for after an edit is a report
    /// of that edit; none for a read of the published snapshot, which must
    /// never wait on analysis ([LSP-NON-INTERFERENCE-NONBLOCKING]).
    fn notifications_before(&self, method: &str) -> u64 {
        if super::routes::reads_snapshot(method) {
            0
        } else {
            self.queued
        }
    }

    /// Runs one admitted request and queues its response, once `before`
    /// notifications have been handled.
    fn spawn(&mut self, answer: super::Answer, before: u64) {
        let client = self.session.client.clone();
        let mut handled = self.handled.clone();
        let _task = self.requests.spawn(async move {
            let caught_up = handled.wait_for(|done| *done >= before).await.is_ok();
            tracing::trace!(caught_up, "request released behind earlier notifications");
            let _queued = client.send_outbound(answer.await).await;
        });
    }

    /// Handles a notification; `Some` when it is `exit`.
    async fn notification(&mut self, method: String, params: Option<Value>) -> Option<ServeEnd> {
        let params = params.unwrap_or(Value::Null);
        match method.as_str() {
            EXIT_METHOD => return Some(self.exit()),
            CANCEL_METHOD => self
                .session
                .dispatcher
                .cancellation_handle()
                .cancel_request(&params),
            _ if !self.session.takes_notifications(&method) => (),
            _ => {
                super::routes::observe(&self.session.backend, &method, &params);
                self.queued = self.queued.saturating_add(1);
                if self.notifications.send((method, params)).await.is_err() {
                    tracing::error!("notification worker stopped");
                }
            }
        }
        None
    }

    /// [LSP-LIFECYCLE] `exit` is orderly only after `shutdown`.
    fn exit(&self) -> ServeEnd {
        if self.session.phase.get() == Phase::ShutDown {
            ServeEnd::ExitAfterShutdown
        } else {
            ServeEnd::ExitWithoutShutdown
        }
    }
}

/// [LSP-LIFECYCLE] A stream that ended or broke is a client that went away.
fn closed(error: &FramingError) -> ServeEnd {
    if !matches!(error, FramingError::Closed) {
        tracing::warn!(%error, "editor stream failed");
    }
    ServeEnd::ClientVanished
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refilled_queue_dispatches_a_bounded_prefix_and_preserves_the_remainder() -> anyhow::Result<()>
    {
        const URI: &str = "file:///bounded.rs";
        let frame = |version: usize| {
            (
                DidChangeTextDocument::METHOD.to_owned(),
                serde_json::json!({
                    "textDocument": { "uri": URI, "version": version },
                    "contentChanges": [{ "text": version.to_string() }]
                }),
            )
        };
        for queued in 0..=INBOUND_CAPACITY {
            let (sender, mut queue) = mpsc::channel(INBOUND_CAPACITY);
            let (method, first) = frame(0);
            for version in 1..=queued {
                sender.try_send(frame(version))?;
            }
            let mut pending = None;
            let (work, absorbed) = coalesce_notification(method, first, &mut pending, &mut queue);
            let total = queued.saturating_add(1);
            let expected = total.min(INBOUND_CAPACITY);
            let last = expected.saturating_sub(1);
            let DispatchedNotification::CoalescedDidChange(params) = work else {
                anyhow::bail!("expected coalesced didChange");
            };
            assert_eq!(absorbed, u64::try_from(expected)?);
            assert_eq!(params.text_document.version, i32::try_from(last)?);
            assert_eq!(params.text_document.uri.as_str(), URI);
            assert_eq!(params.content_changes.len(), 1);
            assert_eq!(
                params.content_changes.first().map(|change| &change.text),
                Some(&last.to_string())
            );
            assert!(pending.is_none());
            assert_eq!(queue.len(), total.saturating_sub(expected));
            for version in expected..=queued {
                assert_eq!(queue.try_recv()?, frame(version));
            }
        }
        Ok(())
    }
}

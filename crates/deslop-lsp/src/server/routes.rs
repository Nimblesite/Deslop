//! The methods Deslop answers, registered on the `lspkit-server` dispatcher
//! ([LSP-CAPABILITIES], [LSP-CUSTOM-METHODS]).

use std::{future::Future, sync::Arc};

use lsp_types::{
    notification::{
        DidChangeConfiguration, DidChangeTextDocument, DidChangeWatchedFiles, DidCloseTextDocument,
        DidOpenTextDocument, Initialized, Notification,
    },
    request::{
        CodeActionRequest, CodeActionResolveRequest, CodeLensRequest, DocumentDiagnosticRequest,
        ExecuteCommand, Initialize, Request, Shutdown,
    },
    ExecuteCommandParams,
};
use lspkit_server::{CancellationToken, Dispatcher, HandlerResult};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::{
    backend::LspBackend,
    commands, custom_methods as custom,
    jsonrpc::{internal_error, invalid_params, request_cancelled, LspResult},
};

/// Heavy report/session requests answered at once; the rest wait their turn
/// inside [`answer`] so they stay cancellable and never starve immediate
/// control or snapshot reads ([LSP-TRANSPORT-DISPATCH], [LIVE-COLD-START]).
const REQUEST_CONCURRENCY: usize = 4;

/// Registers `$handler` for `$method`:
/// - default: awaits the first report, acquires a concurrency permit inside
///   [`answer`] (cancellable while waiting), then runs the async handler.
/// - `command`: like default, but only awaits the first report for commands
///   that read report state so `refreshReport` can recover after a failed scan.
/// - `fast`: async handler that neither needs the first report nor a permit.
/// - `read`: lock-free snapshot read; never blocks or fails during cold start.
/// - `open`: `initialize`, fallible without report wait or permit.
macro_rules! route {
    ($dispatcher:expr, $backend:expr, $permits:expr, $method:expr, $handler:path) => {
        route!(@register $dispatcher, $backend, $permits, $method, |backend, permits, params| {
            let parsed = parse(params)?;
            await_first_report(backend).await?;
            let permit = acquire_permit(&permits).await?;
            let result = $handler(backend, parsed).await;
            drop(permit);
            result
        })
    };
    (command $dispatcher:expr, $backend:expr, $permits:expr, $method:expr, $handler:path) => {
        route!(@register $dispatcher, $backend, $permits, $method, |backend, permits, params| {
            let parsed: ExecuteCommandParams = parse(params)?;
            if commands::requires_first_report(&parsed.command) {
                await_first_report(backend).await?;
            }
            let permit = acquire_permit(&permits).await?;
            let result = $handler(backend, parsed).await;
            drop(permit);
            result
        })
    };
    (fast $dispatcher:expr, $backend:expr, $permits:expr, $method:expr, $handler:path) => {
        route!(@register $dispatcher, $backend, $permits, $method, |backend, _permits, params| {
            $handler(backend, parse(params)?).await
        })
    };
    (read $dispatcher:expr, $backend:expr, $permits:expr, $method:expr, $handler:path) => {
        route!(@register $dispatcher, $backend, $permits, $method, |backend, _permits, params| {
            Ok($handler(backend, &parse(params)?))
        })
    };
    (open $dispatcher:expr, $backend:expr, $permits:expr, $method:expr, $handler:path) => {
        route!(@register $dispatcher, $backend, $permits, $method, |backend, _permits, params| {
            $handler(backend, &parse(params)?)
        })
    };
    (@register $dispatcher:expr, $backend:expr, $permits:expr, $method:expr, |$held:ident, $sem:ident, $params:ident| $body:block) => {{
        let backend = Arc::clone($backend);
        let permits = Arc::clone($permits);
        $dispatcher.register($method, move |$params: Value, cancel: CancellationToken| {
            let backend = Arc::clone(&backend);
            let $sem = Arc::clone(&permits);
            async move {
                let $held: &LspBackend = &backend;
                answer(cancel, async $body).await
            }
        });
    }};
}

/// Waits for the first measured report on custom LSP report queries
/// ([LIVE-COLD-START]). Additive snapshot reads bypass this gate and answer
/// immediately from the published snapshot ([LSP-NON-INTERFERENCE-NONBLOCKING]).
async fn await_first_report(backend: &LspBackend) -> LspResult<()> {
    backend
        .service()
        .wait_first_report()
        .await
        .map_err(internal_error)
}

/// Acquires one concurrency slot inside [`answer`] so queued requests remain
/// cancellable via `$/cancelRequest` ([LSP-TRANSPORT-DISPATCH]).
async fn acquire_permit(permits: &Semaphore) -> LspResult<SemaphorePermit<'_>> {
    permits
        .acquire()
        .await
        .map_err(|_| internal_error("request concurrency limiter closed"))
}

/// Requests answered from the published report snapshot. They never wait
/// for an analysis pass, so they do not wait for the edits read before them
/// either ([LSP-NON-INTERFERENCE-NONBLOCKING]).
const SNAPSHOT_READS: [&str; 3] = [
    DocumentDiagnosticRequest::METHOD,
    CodeActionRequest::METHOD,
    CodeLensRequest::METHOD,
];

/// Whether `method` is answered from the snapshot without waiting on the session.
pub(super) fn reads_snapshot(method: &str) -> bool {
    SNAPSHOT_READS.contains(&method)
}

/// Registers every request Deslop answers.
pub(super) fn register(dispatcher: &Dispatcher, backend: &Arc<LspBackend>) {
    let permits = Arc::new(Semaphore::new(REQUEST_CONCURRENCY));
    register_standard(dispatcher, backend, &permits);
    register_reports(dispatcher, backend, &permits);
    register_session(dispatcher, backend, &permits);
}

/// The base-protocol requests ([LSP-CAPABILITIES]).
fn register_standard(dispatcher: &Dispatcher, backend: &Arc<LspBackend>, permits: &Arc<Semaphore>) {
    use LspBackend as Backend;
    route!(open dispatcher, backend, permits, Initialize::METHOD, Backend::initialize);
    route!(read dispatcher, backend, permits, DocumentDiagnosticRequest::METHOD, Backend::diagnostic);
    route!(read dispatcher, backend, permits, CodeActionRequest::METHOD, Backend::code_action);
    route!(read dispatcher, backend, permits, CodeLensRequest::METHOD, Backend::code_lens);
    route!(
        dispatcher,
        backend,
        permits,
        CodeActionResolveRequest::METHOD,
        Backend::code_action_resolve
    );
    route!(
        command dispatcher,
        backend,
        permits,
        ExecuteCommand::METHOD,
        Backend::execute_command
    );
    // `shutdown` has nothing to flush: admission already stopped new work.
    dispatcher.register(Shutdown::METHOD, |_params, _cancel| {
        std::future::ready(HandlerResult::Ok(Value::Null))
    });
}

/// The `deslop/*` report reads ([LSP-CUSTOM-METHODS]).
fn register_reports(dispatcher: &Dispatcher, backend: &Arc<LspBackend>, permits: &Arc<Semaphore>) {
    route!(
        dispatcher,
        backend,
        permits,
        custom::REPORT_GET,
        custom::report_get
    );
    route!(
        dispatcher,
        backend,
        permits,
        custom::REPORT_DELTA,
        custom::report_delta
    );
    route!(
        dispatcher,
        backend,
        permits,
        custom::REPORT_FOR_FILE,
        custom::report_for_file
    );
    route!(
        dispatcher,
        backend,
        permits,
        custom::REPORT_FOR_RANGE,
        custom::report_for_range
    );
    route!(
        dispatcher,
        backend,
        permits,
        custom::CLUSTER_BY_ID,
        custom::cluster_by_id
    );
    route!(
        dispatcher,
        backend,
        permits,
        custom::PAIR_COMPARE,
        custom::pair_compare
    );
    route!(
        dispatcher,
        backend,
        permits,
        custom::FIND_SIMILAR,
        custom::find_similar
    );
    route!(
        fast dispatcher,
        backend,
        permits,
        custom::REPORT_SCHEMA_DOC,
        custom::report_schema_doc
    );
    route!(
        dispatcher,
        backend,
        permits,
        custom::VIRTUAL_DOCUMENT,
        custom::virtual_document
    );
}

/// The `deslop/*` session controls ([LSP-CUSTOM-METHODS]).
fn register_session(dispatcher: &Dispatcher, backend: &Arc<LspBackend>, permits: &Arc<Semaphore>) {
    route!(
        fast dispatcher,
        backend,
        permits,
        custom::LIST_MODELS,
        custom::embedding_list_models
    );
    route!(
        dispatcher,
        backend,
        permits,
        custom::SET_MODEL,
        custom::embedding_set_model
    );
    route!(
        dispatcher,
        backend,
        permits,
        custom::SESSION_CONFIG,
        custom::session_config
    );
    route!(fast dispatcher, backend, permits, custom::CPU_REPORT, custom::cpu_report);
}

/// Applies the part of a notification that must take effect as it is read,
/// before any request read after it: settings, which snapshot reads consult.
pub(super) fn observe(backend: &LspBackend, method: &str, params: &Value) {
    if method != DidChangeConfiguration::METHOD {
        return;
    }
    match serde_json::from_value(params.clone()) {
        Ok(params) => backend.configuration_read(&params),
        Err(error) => tracing::warn!(method, %error, "notification params not understood"),
    }
}

/// Runs the handler for one notification; an unknown method is ignored, as
/// the base protocol requires.
pub(super) async fn notify(backend: &LspBackend, method: &str, params: Value) {
    match method {
        Initialized::METHOD => backend.initialized().await,
        DidChangeConfiguration::METHOD => {
            deliver(method, params, |p| backend.did_change_configuration(p)).await;
        }
        DidChangeWatchedFiles::METHOD => {
            deliver(method, params, |p| backend.did_change_watched_files(p)).await;
        }
        DidOpenTextDocument::METHOD => deliver(method, params, |p| backend.did_open(p)).await,
        DidChangeTextDocument::METHOD => deliver(method, params, |p| backend.did_change(p)).await,
        DidCloseTextDocument::METHOD => deliver(method, params, |p| backend.did_close(p)).await,
        _ => tracing::debug!(method, "unhandled notification ignored"),
    }
}

/// Reads a notification's params and hands them to `handler`; params that
/// do not fit are logged, since a notification has no reply to fail.
async fn deliver<P, F, Fut>(method: &str, params: Value, handler: F)
where
    P: DeserializeOwned,
    F: FnOnce(P) -> Fut,
    Fut: Future<Output = ()>,
{
    match serde_json::from_value(params) {
        Ok(params) => handler(params).await,
        Err(error) => tracing::warn!(method, %error, "notification params not understood"),
    }
}

/// Reads request params as the handler's parameter type.
fn parse<P: DeserializeOwned>(params: Value) -> LspResult<P> {
    serde_json::from_value(params).map_err(|error| invalid_params(error.to_string()))
}

/// Awaits `work` unless the request is cancelled first, and shapes the
/// outcome for the dispatcher.
pub(super) async fn answer<R, W>(cancel: CancellationToken, work: W) -> HandlerResult
where
    R: Serialize,
    W: Future<Output = LspResult<R>>,
{
    let outcome = tokio::select! {
        biased;
        () = cancel.cancelled() => Err(request_cancelled()),
        outcome = work => outcome,
    };
    let serialised = outcome
        .and_then(|value| serde_json::to_value(value).map_err(|e| internal_error(e.to_string())));
    match serialised {
        Ok(value) => HandlerResult::Ok(value),
        Err(error) => HandlerResult::Err(error),
    }
}

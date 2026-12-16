//! [LIVE-COLD-START] [LSP-TRANSPORT-DISPATCH] [LSP-NON-INTERFERENCE-NONBLOCKING]
//! Cold-start isolation, handshake frame ordering, concurrency non-starvation,
//! and recovery after a failed first scan.

use serde_json::{json, Value};

use super::*;
use crate::{commands::REFRESH_REPORT, custom_methods as custom, notifications::ANALYSIS_STATE};

const INIT_ID: i64 = 10;
const FIRST_PARKED_ID: i64 = 20;
const PARKED_COUNT: i64 = 4;
const CANCELLED_ID: i64 = 30;
const LENS_ID: i64 = 31;
const ACTION_ID: i64 = 32;
const DIAG_ID: i64 = 33;
const CPU_ID: i64 = 34;
const SCHEMA_ID: i64 = 35;
const SHUTDOWN_ID: i64 = 36;
const BROKEN_TOML: &str = "[broken";
const CONFIG_FILE: &str = ".deslop.toml";
const SAMPLE_FILE: &str = "Sample.cs";
const SAMPLE_SOURCE: &str = "class Sample {}\n";

/// Sends a request frame and waits for the matching reply, skipping notifications.
async fn request_reply(
    editor: &mut Editor,
    id: i64,
    method: &str,
    params: Value,
) -> TestResult<Message> {
    let req = Message::request(RequestId::Number(id), method, params);
    editor.writer.write_message(&req).await?;
    read_reply_for(&mut editor.reader, id).await
}

/// Reads frames until response `id` arrives, failing on EOF or timeout.
async fn read_reply_for<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    id: i64,
) -> TestResult<Message> {
    let wanted = RequestId::Number(id);
    timeout(NEVER, async {
        loop {
            let frame = read_message(reader).await?;
            if frame.id.as_ref() == Some(&wanted) {
                return Ok(frame);
            }
        }
    })
    .await?
}

/// A workspace holding the sample file, with that file's URI.
fn sample_workspace() -> TestResult<(tempfile::TempDir, String)> {
    let workspace = tempfile::tempdir()?;
    let file = workspace.path().join(SAMPLE_FILE);
    std::fs::write(&file, SAMPLE_SOURCE)?;
    let uri = crate::backend::path_to_uri(&file).ok_or("sample file has a URI")?;
    Ok((workspace, uri.to_string()))
}

/// A session opened on `root` with the default backend.
fn opened(root: &std::path::Path) -> TestResult<(Session, ClientSocket)> {
    let root = root.to_path_buf();
    Ok(connect(move |client| default_backend(client, root))?)
}

/// Opens a served uninitialised session whose first scan cannot commit while
/// the caller holds the returned session lock.
fn cold_editor() -> TestResult<(
    Editor,
    Arc<tokio::sync::Mutex<deslop_core::live::AnalysisSession>>,
    String,
)> {
    let (workspace, uri) = sample_workspace()?;
    let (session, socket) = opened(workspace.path())?;
    let analysis = session.backend().service().session();
    Ok((serve(session, socket, workspace), analysis, uri))
}

/// Asserts that `initialize` is answered before any custom server notification.
async fn assert_initialize_precedes_notifications(editor: &mut Editor) -> TestResult {
    let init = Message::request(
        RequestId::Number(INIT_ID),
        "initialize",
        json!({ "capabilities": {} }),
    );
    editor.writer.write_message(&init).await?;
    let frame = timeout(NEVER, read_message(&mut editor.reader)).await??;
    assert_eq!(
        frame.id,
        Some(RequestId::Number(INIT_ID)),
        "initialize response must precede any custom notification: {frame:?}"
    );
    assert!(frame.error.is_none(), "initialize must succeed: {frame:?}");
    Ok(())
}

/// Asserts `codeLens` and `diagnostic` answer empty snapshots during cold start.
async fn assert_cold_lens_and_diagnostic(editor: &mut Editor, uri: &str) -> TestResult {
    let lens = request_reply(
        editor,
        LENS_ID,
        "textDocument/codeLens",
        json!({ "textDocument": { "uri": uri } }),
    )
    .await?;
    assert!(lens.error.is_none(), "codeLens must not fail: {lens:?}");
    assert_eq!(lens.result, Some(json!([])));
    let diag = request_reply(
        editor,
        DIAG_ID,
        "textDocument/diagnostic",
        json!({ "textDocument": { "uri": uri } }),
    )
    .await?;
    assert!(diag.error.is_none(), "diagnostic must not fail: {diag:?}");
    assert_eq!(
        diag.result.as_ref().and_then(|v| v.pointer("/items")),
        Some(&json!([]))
    );
    Ok(())
}

/// Asserts `codeAction` answers without `-32005` during cold start.
async fn assert_cold_code_action(editor: &mut Editor, uri: &str) -> TestResult {
    let params = json!({
        "textDocument": { "uri": uri },
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
        "context": { "diagnostics": [] }
    });
    let action = request_reply(editor, ACTION_ID, "textDocument/codeAction", params).await?;
    assert!(
        action.error.is_none(),
        "codeAction must not fail: {action:?}"
    );
    Ok(())
}

/// Asserts fast routes and queued cancellation succeed while 4 report reads wait.
async fn assert_fast_routes_and_cancellation(editor: &mut Editor) -> TestResult {
    let cpu = request_reply(editor, CPU_ID, custom::CPU_REPORT, json!({})).await?;
    assert!(cpu.error.is_none(), "cpuReport must not starve: {cpu:?}");
    let schema = request_reply(editor, SCHEMA_ID, custom::REPORT_SCHEMA_DOC, json!({})).await?;
    assert!(
        schema.error.is_none()
            && schema
                .result
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|doc| !doc.is_empty()),
        "reportSchemaDoc must serve static schema during cold start: {schema:?}"
    );
    let extra = Message::request(
        RequestId::Number(CANCELLED_ID),
        custom::REPORT_GET,
        json!({}),
    );
    editor.writer.write_message(&extra).await?;
    let cancel = Message::notification("$/cancelRequest", json!({ "id": CANCELLED_ID }));
    editor.writer.write_message(&cancel).await?;
    let cancelled = read_reply_for(&mut editor.reader, CANCELLED_ID).await?;
    assert_eq!(
        cancelled.error.map(|error| error.code),
        Some(crate::jsonrpc::REQUEST_CANCELLED)
    );
    Ok(())
}

#[tokio::test]
async fn cold_start_never_starves_snapshot_reads_fast_routes_cancel_or_shutdown() -> TestResult {
    let (mut editor, analysis, uri) = cold_editor()?;
    let hold = analysis.lock().await;
    assert_initialize_precedes_notifications(&mut editor).await?;
    for offset in 0..PARKED_COUNT {
        let req = Message::request(
            RequestId::Number(FIRST_PARKED_ID + offset),
            custom::REPORT_GET,
            json!({}),
        );
        editor.writer.write_message(&req).await?;
    }
    assert_cold_lens_and_diagnostic(&mut editor, &uri).await?;
    assert_cold_code_action(&mut editor, &uri).await?;
    assert_fast_routes_and_cancellation(&mut editor).await?;
    let shutdown = editor.shut_down(SHUTDOWN_ID).await?;
    assert!(
        shutdown.error.is_none(),
        "shutdown must not starve: {shutdown:?}"
    );
    drop(hold);
    Ok(())
}

/// Boots a session whose `.deslop.toml` is broken and waits for the first scan to fail.
async fn failed_startup_session() -> TestResult<(Session, ClientSocket, tempfile::TempDir, String)>
{
    let (workspace, uri) = sample_workspace()?;
    std::fs::write(workspace.path().join(CONFIG_FILE), BROKEN_TOML)?;
    let (session, socket) = opened(workspace.path())?;
    let outcome = timeout(NEVER, session.backend().service().wait_first_report()).await?;
    assert!(
        outcome.is_err(),
        "broken .deslop.toml must fail the first scan"
    );
    session.phase.set(Phase::Initialized);
    Ok((session, socket, workspace, uri))
}

/// Asserts that `initialized` now reports `idle` after recovery cleared the error.
async fn assert_startup_state_is_idle(session: &Session, socket: &mut ClientSocket) -> TestResult {
    while socket.try_next().is_some() {}
    let _handled = session
        .call(Message::notification("initialized", json!({})))
        .await;
    let mut saw_idle = false;
    while let Some(frame) = socket.try_next() {
        if frame.method.as_deref() == Some(ANALYSIS_STATE)
            && frame.params.as_ref().and_then(|p| p.get("state")) == Some(&json!("idle"))
        {
            saw_idle = true;
        }
    }
    assert!(
        saw_idle,
        "startup state must transition to idle after recovery"
    );
    Ok(())
}

/// Calls one request directly on `session`, requiring a response frame.
async fn call_request(
    session: &Session,
    id: i64,
    method: &str,
    params: Value,
) -> TestResult<Message> {
    session
        .call(Message::request(RequestId::Number(id), method, params))
        .await
        .ok_or_else(|| format!("missing response for {method}").into())
}

#[tokio::test]
async fn failed_first_scan_recovers_via_refresh_report_and_keeps_snapshot_reads_clean() -> TestResult
{
    let (session, mut socket, workspace, uri) = failed_startup_session().await?;
    let lens = call_request(
        &session,
        LENS_ID,
        "textDocument/codeLens",
        json!({ "textDocument": { "uri": uri } }),
    )
    .await?;
    assert!(lens.error.is_none() && lens.result == Some(json!([])));
    let before = call_request(&session, FIRST_PARKED_ID, custom::REPORT_GET, json!({})).await?;
    assert!(before.error.is_some(), "reportGet fails before recovery");

    std::fs::remove_file(workspace.path().join(CONFIG_FILE))?;
    let refresh = call_request(
        &session,
        SECOND_ID,
        "workspace/executeCommand",
        json!({ "command": REFRESH_REPORT }),
    )
    .await?;
    assert!(
        refresh.error.is_none(),
        "refreshReport must recover: {refresh:?}"
    );
    assert_eq!(
        session.backend().service().first_report_status(),
        Some(Ok(()))
    );
    let after = call_request(&session, SCHEMA_ID, custom::REPORT_GET, json!({})).await?;
    assert!(after.error.is_none(), "reportGet must succeed: {after:?}");
    let checked = assert_startup_state_is_idle(&session, &mut socket).await;
    drop((session, socket, workspace));
    checked
}

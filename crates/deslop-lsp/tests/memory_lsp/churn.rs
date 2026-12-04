//! [LIVE-SCHEDULER-HEAP-STEADY] [LIVE-OPEN-BUFFERS] [SEVERITY-CONFIG] LSP
//! churn the first test in this target does not cover, each driven through a
//! real [`Session`] over `lspkit-server`: unsaved buffers edited by range and
//! closed without saving, diagnostic settings toggled and malformed, the whole
//! request surface between edits, and opens of files the corpus never admits.

//! [`reads`] is the request surface every round reads; [`storm`] issues it
//! thousands of times over one session.

mod reads;
mod storm;

use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::PoisonError,
};

use anyhow::{Context, Result};
use deslop_core::live::transport::IpcMode;
use deslop_lsp::{
    backend::{LspBackend, LspEmbeddingConfig},
    server::{connect, ClientSocket, Session},
};
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use super::{
    class_source, notify, request, uri_string, write_class, ALLOCATOR, EDITED, MAX_GROWTH_BYTES,
    MEASURED_ROUNDS, MEASURING, MIN_NODES, RESIDENT_FILES, SETTLED, WARM_ROUNDS,
};
use reads::{editor_reads, report_get, request_surface};

/// Padding every unsaved buffer and every unsupported file carries, so a
/// retained copy dwarfs allocator noise.
const PADDING_BYTES: usize = 16_384;

/// Files the editor opens that the corpus never admits.
const UNSUPPORTED_FILE: &str = "notes.txt";
const UNSUPPORTED_TEXT: &str = "scratch notes the corpus never analyses";

/// Diagnostic settings that publish every affected workspace file.
fn settings_workspace() -> Value {
    json!({"deslop": {"diagnostics": {"enabled": true, "scope": "workspace"}}})
}

/// Diagnostic settings that publish nothing.
fn settings_off() -> Value {
    json!({"deslop": {"diagnostics": {"enabled": false}}})
}

/// Diagnostic settings naming a kind that does not exist.
fn settings_malformed() -> Value {
    json!({"deslop": {"diagnostics": {"severityByKind": {"nope": "loud"}}}})
}

/// One round over a connected session, as the rounds below are handed to the
/// measurement; each test repeats a round by calling it again.
type RoundFuture<'a> = Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

/// Requires `grown` to sit within the bound, naming the scenario that produced it.
pub(super) fn assert_steady(grown: usize, scenario: &str) {
    assert!(
        grown <= MAX_GROWTH_BYTES,
        "{scenario}: {MEASURED_ROUNDS} LSP rounds that each restore the workspace left {grown} more heap bytes held: past the {MAX_GROWTH_BYTES}-byte bound, so a round leaks"
    );
}

/// Builds the production backend over `root`, watcher and IPC socket included.
fn backend_for(
    root: &Path,
) -> impl FnOnce(deslop_lsp::Client) -> Result<LspBackend, deslop_core::live::LiveError> + '_ {
    let embedding = LspEmbeddingConfig::default();
    move |client| {
        LspBackend::new_with_config(
            client,
            root.to_path_buf(),
            MIN_NODES,
            &embedding,
            IpcMode::platform_default(),
        )
    }
}

/// Connects a session over `root` and runs `initialize`.
pub(super) async fn connected(root: &Path) -> Result<(Session, ClientSocket)> {
    let (session, socket) = connect(backend_for(root)).context("connect lsp session")?;
    let _init = request(
        &session,
        INITIALIZE_ID,
        "initialize",
        json!({ "capabilities": {} }),
    )
    .await?;
    notify(&session, "initialized", json!({})).await;
    Ok((session, socket))
}

/// Id of the one `initialize` request a session takes.
pub(super) const INITIALIZE_ID: i64 = 1;

/// First id the rounds' requests hand out.
pub(super) const FIRST_ROUND_ID: i64 = 100;

/// A temporary workspace holding the resident duplicate files.
pub(super) fn seeded_root() -> Result<tempfile::TempDir> {
    let workspace = tempfile::tempdir().context("tempdir")?;
    for name in RESIDENT_FILES {
        write_class(workspace.path(), name, SETTLED)?;
    }
    Ok(workspace)
}

/// Runs `round` `count` times over the session.
async fn run_rounds<F>(
    session: &Session,
    root: &Path,
    next_id: &mut i64,
    round: &F,
    count: u32,
) -> Result<()>
where
    F: for<'a> Fn(&'a Session, &'a Path, &'a mut i64) -> RoundFuture<'a>,
{
    for _ in 0..count {
        round(session, root, next_id).await?;
    }
    Ok(())
}

/// Heap the measured rounds added after the warm rounds, with the outbound
/// frames drained so queued notifications never count as retained.
pub(super) async fn heap_growth<F>(round: F) -> Result<usize>
where
    F: for<'a> Fn(&'a Session, &'a Path, &'a mut i64) -> RoundFuture<'a>,
{
    let workspace = seeded_root()?;
    let root = workspace.path();
    let (session, socket) = connected(root).await?;
    let drain = drain_frames(socket);
    let mut next_id = FIRST_ROUND_ID;
    run_rounds(&session, root, &mut next_id, &round, WARM_ROUNDS).await?;
    let warm_heap = ALLOCATOR.current_usage();
    run_rounds(&session, root, &mut next_id, &round, MEASURED_ROUNDS).await?;
    let grown = ALLOCATOR.current_usage().saturating_sub(warm_heap);
    drain.abort();
    Ok(grown)
}

/// Heap one scenario's rounds leave held, measured on a multi-thread
/// runtime with the LSP's worker count while holding the measuring turn.
fn growth_over<F>(round: F) -> Result<usize>
where
    F: for<'a> Fn(&'a Session, &'a Path, &'a mut i64) -> RoundFuture<'a>,
{
    run_measured(heap_growth(round))
}

/// Runs `scenario` on a multi-thread runtime with the LSP's worker count
/// while holding the measuring turn; returns the heap it measured.
pub(super) fn run_measured(scenario: impl Future<Output = Result<usize>>) -> Result<usize> {
    let turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .enable_all()
        .build()
        .context("runtime")?;
    let grown = runtime.block_on(scenario)?;
    drop(turn);
    Ok(grown)
}

/// Reads every frame the session queues so its outbox never blocks.
pub(super) fn drain_frames(mut socket: ClientSocket) -> JoinHandle<()> {
    tokio::spawn(async move { while socket.next().await.is_some() {} })
}

/// A padded copy of `text`: a trailing comment the size of the padding.
fn padded(text: &str) -> String {
    format!("{text}\n// {}\n", "x".repeat(PADDING_BYTES))
}

/// `textDocument/didOpen` for `uri` holding `text`.
async fn open(session: &Session, uri: &str, language: &str, text: &str) {
    notify(
        session,
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": language, "version": 1, "text": text } }),
    )
    .await;
}

/// `textDocument/didClose` for `uri`.
async fn close(session: &Session, uri: &str) {
    notify(
        session,
        "textDocument/didClose",
        json!({ "textDocument": { "uri": uri } }),
    )
    .await;
}

/// A whole-buffer `textDocument/didChange` of `text` at `version`.
async fn replace_whole(session: &Session, uri: &str, version: i64, text: &str) {
    notify(
        session,
        "textDocument/didChange",
        json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] }),
    )
    .await;
}

/// Replaces line `line` (zero-based) of `uri` with `indent` and `body`.
async fn replace_line(
    session: &Session,
    uri: &str,
    version: i64,
    line: usize,
    indent: &str,
    body: &str,
) {
    let range = json!({
        "start": { "line": line, "character": 0 },
        "end": { "line": line.saturating_add(1), "character": 0 }
    });
    let change = json!({ "range": range, "text": format!("{indent}{body}\n") });
    notify(
        session,
        "textDocument/didChange",
        json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": [change] }),
    )
    .await;
}

/// Leading whitespace of the settled body line in `text`, with its index.
fn body_indent(text: &str) -> Result<(usize, String)> {
    let line = body_line(text)?;
    let indent = text
        .lines()
        .nth(line)
        .context("body line exists")?
        .chars()
        .take_while(|character| character.is_whitespace())
        .collect();
    Ok((line, indent))
}

/// Opens `text` at `path`, replaces the body line by range with `body`, puts
/// the settled body back, and closes the buffer without saving.
async fn edit_by_range(session: &Session, path: &Path, text: &str, body: &str) -> Result<()> {
    let uri = uri_string(path)?;
    let (line, indent) = body_indent(text)?;
    open(session, &uri, "csharp", text).await;
    replace_line(session, &uri, 2, line, &indent, body).await;
    replace_line(session, &uri, 3, line, &indent, SETTLED).await;
    close(session, &uri).await;
    Ok(())
}

/// Zero-based index of the line holding the settled body in `text`.
fn body_line(text: &str) -> Result<usize> {
    text.lines()
        .position(|line| line.contains(SETTLED))
        .context("text holds the settled body")
}

/// The file whose buffer every round edits.
pub(super) const EDITED_FILE: &str = "Ledger.cs";

/// [LIVE-OPEN-BUFFERS] Opens each resident file padded, replaces its body by
/// range twice, closes it without saving, then reads every surface.
async fn buffer_round(session: &Session, root: &Path, next_id: &mut i64) -> Result<()> {
    for name in RESIDENT_FILES {
        let path = root.join(name);
        let stem = name.trim_end_matches(".cs");
        let text = padded(&class_source(stem, SETTLED));
        edit_by_range(session, &path, &text, EDITED).await?;
    }
    request_surface(session, next_id, root).await
}

/// Unsaved buffers edited by range and discarded, across files and with the
/// full request surface between edits, must leave nothing behind.
#[test]
fn range_edited_unsaved_buffers_and_request_surface_return_the_heap_to_where_it_was() -> Result<()>
{
    let grown =
        growth_over(|session, root, next_id| Box::pin(buffer_round(session, root, next_id)))?;
    assert_steady(
        grown,
        "range-edit and discard padded unsaved buffers, then read every surface",
    );
    Ok(())
}

/// Worker threads of each round's runtime.
pub(super) const WORKER_THREADS: usize = 2;

/// Toggles diagnostic publication on and off, sends a malformed update, and
/// reads the editor surfaces under each setting.
async fn settings_round(session: &Session, root: &Path, next_id: &mut i64) -> Result<()> {
    let report = report_get(session, next_id).await?;
    for settings in [settings_workspace(), settings_malformed(), settings_off()] {
        notify(
            session,
            "workspace/didChangeConfiguration",
            json!({ "settings": settings }),
        )
        .await;
        editor_reads(session, next_id, &root.join(EDITED_FILE), &report).await?;
    }
    Ok(())
}

/// [SEVERITY-CONFIG] Valid, malformed and disabling settings updates publish,
/// refuse and clear diagnostics; neither the settings nor the published
/// payloads may accumulate across updates.
#[test]
fn diagnostic_settings_toggles_return_the_heap_to_where_it_was() -> Result<()> {
    let grown =
        growth_over(|session, root, next_id| Box::pin(settings_round(session, root, next_id)))?;
    assert_steady(grown, "toggle, malform and disable diagnostic settings");
    Ok(())
}

/// Opens `text` at `path`, replaces the whole buffer by `replacement`, and
/// closes it without saving.
async fn open_replace_close(
    session: &Session,
    path: &Path,
    text: &str,
    replacement: &str,
) -> Result<()> {
    let uri = uri_string(path)?;
    open(session, &uri, "plaintext", text).await;
    replace_whole(session, &uri, 2, replacement).await;
    close(session, &uri).await;
    Ok(())
}

/// A class file in a workspace of its own, outside the session's root.
fn outside_workspace_file() -> Result<(tempfile::TempDir, PathBuf)> {
    let outside = tempfile::tempdir().context("outside dir")?;
    let file = outside.path().join("Outside.cs");
    std::fs::write(&file, class_source("Outside", SETTLED)).context("write outside file")?;
    Ok((outside, file))
}

/// A file the corpus never admits, opened padded and replaced, and a path
/// outside the workspace, both read by the editor surfaces.
async fn inadmissible_round(session: &Session, root: &Path, next_id: &mut i64) -> Result<()> {
    let notes = root.join(UNSUPPORTED_FILE);
    let text = padded(UNSUPPORTED_TEXT);
    std::fs::write(&notes, &text).context("write unsupported file")?;
    open_replace_close(session, &notes, &text, &padded(EDITED)).await?;
    std::fs::remove_file(&notes).context("remove unsupported file")?;
    let report = report_get(session, next_id).await?;
    editor_reads(session, next_id, &notes, &report).await?;
    let (outside, outside_file) = outside_workspace_file()?;
    let text = padded(&class_source("Outside", SETTLED));
    edit_by_range(session, &outside_file, &text, EDITED).await?;
    editor_reads(session, next_id, &outside_file, &report).await?;
    drop(outside);
    Ok(())
}

/// An open buffer for a file the extension, exclusion or workspace gate
/// rejects is forgotten on close like any other; an out-of-workspace open,
/// refused before its text is kept, leaves nothing at all.
#[test]
fn inadmissible_opens_return_the_heap_to_where_it_was() -> Result<()> {
    let grown =
        growth_over(|session, root, next_id| Box::pin(inadmissible_round(session, root, next_id)))?;
    assert_steady(
        grown,
        "open, edit, close and delete unsupported and out-of-workspace files",
    );
    Ok(())
}

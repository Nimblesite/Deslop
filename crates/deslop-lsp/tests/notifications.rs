//! End-to-end notification coverage for the LSP binary.
//!
//! Drives real JSON-RPC frames over stdio so normal VS Code
//! notifications cannot regress to being rejected or warned about.

use std::{
    fs,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdin, ChildStdout},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

use anyhow::{anyhow, ensure, Result};

use crate::common::{reports::REPORT_TIMEOUT, *};

/// A decoded protocol frame or a reader failure.
pub(crate) type FrameResult = std::result::Result<serde_json::Value, String>;

#[path = "notifications/ipc.rs"]
mod ipc;

#[path = "notifications/pair_compare.rs"]
mod pair_compare;

/// Two-file C# fixture holding one clone pair.
const CSHARP_FIXTURE: &str = "csharp-small";
/// Dart fixture holding one clone pair.
const DART_FIXTURE: &str = "dart-small";
/// The `csharp-small` file whose rewrite retires the fixture's cluster.
const BETA_FILE: &str = "Beta.cs";
/// The `dart-small` file whose rewrite retires the fixture's cluster.
const DART_BETA_FILE: &str = "beta.dart";
/// Read-only generation history request method.
const REPORT_DELTA: &str = "deslop/reportDelta";
/// Server notification proving the watcher completed analysis.
const REPORT_CHANGED: &str = "deslop/reportChanged";
/// Generation history request baseline field.
const SINCE_GENERATION: &str = "since_generation";
/// Start of the generation history requested for synchronization.
const ZERO_GENERATION: u64 = 0;
/// First generation a published report carries.
const FIRST_GENERATION: u64 = 1;
/// Generation history response pointer.
const DELTA_GENERATION: &str = "/result/to_generation";
/// Published notification generation pointer.
const NOTIFIED_GENERATION: &str = "/params/generation";
/// Removed-cluster count carried by a notification's summary.
const NOTIFIED_REMOVED: &str = "/params/summary/clusters_removed";
/// Bound on the wait for a notification an external save must push.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(10);
/// Bound on the wait for the startup threshold warning.
const WARNING_TIMEOUT: Duration = Duration::from_secs(15);
/// The `.deslop.toml` gate the startup-warning scenario configures.
const BREACH_BUDGET_PERCENT: f64 = 5.0;
/// `window/logMessage` Info level (LSP `MessageType::INFO`).
const LOG_LEVEL_INFO: u64 = 3;
/// `window/showMessage` Warning level (LSP `MessageType::WARN`).
const SHOW_LEVEL_WARNING: u64 = 2;

/// Accepts normal VS Code notifications without fallback warnings.
#[test]
fn vscode_core_notifications_are_implemented_or_explicitly_nooped() -> Result<()> {
    let workspace = copy_fixture(CSHARP_FIXTURE)?;
    let alpha = workspace.path().join("Alpha.cs");
    let mut child = spawn_lsp(workspace.path())?;
    let (mut stdin, mut stdout, stderr) = take_io(&mut child)?;

    let (init_id, init) = initialize_request()?;
    let _init_response = send_and_recv(&mut stdin, &mut stdout, init_id, &init)?;
    for notification in normal_vscode_notifications(&alpha)? {
        write_frame(&mut stdin, &notification)?;
    }
    let (shutdown_id, shutdown) = request("shutdown", &serde_json::Value::Null)?;
    let _shutdown_response = send_and_recv(&mut stdin, &mut stdout, shutdown_id, &shutdown)?;

    let stderr_text = shutdown_and_read_stderr(child, stdin, stderr)?;
    assert!(
        !stderr_text.contains("not implemented"),
        "normal VS Code notifications must be implemented or explicit no-ops: {stderr_text}"
    );
    Ok(())
}

/// [LIVE-NOTIFICATIONS] [PRINCIPLES-LIVE-IS-REACTIVE]
/// A pure-removal edit must push reportChanged and expose the removed cluster
/// ids through reportDelta.
#[test]
fn report_changed_fires_for_pure_removal_delta() -> Result<()> {
    let mut live = LiveFixture::open_with_clusters(CSHARP_FIXTURE)?;
    let changed = live.save_notifying_change(BETA_FILE, unrelated_csharp())?;
    ensure!(
        json_u64(&changed, NOTIFIED_REMOVED)? > 0,
        "reportChanged must describe at least one removed cluster"
    );

    let params = serde_json::json!({ (SINCE_GENERATION): FIRST_GENERATION });
    let delta = request_response(&mut live.stdin, &live.frames, REPORT_DELTA, &params)?;
    ensure!(
        json_array_len(&delta, "/result/clusters_removed")? > 0,
        "reportDelta must include removed cluster ids"
    );
    Ok(())
}

/// [LSP-PUSH-NOTIFICATIONS] The LSP client console must show that Deslop
/// is working. Every analysis pass surfaces a human-readable
/// `window/logMessage`, not only a `tracing` line on stderr the LSP
/// client never renders. Regression for "there is no logging": the
/// LSP4IJ Logs tab (and the VS Code output channel) showed a single
/// `deslop-lsp initialised` line at startup and then stayed silent while
/// Deslop re-analysed the workspace on every save, so the running engine
/// looked dead. An external save must push an Info `window/logMessage`
/// naming the pass and its cluster delta.
#[test]
fn analysis_pass_surfaces_a_window_log_message() -> Result<()> {
    let live = LiveFixture::open_with_clusters(CSHARP_FIXTURE)?;

    // Break the clone pair on disk. The watcher runs a fresh analysis
    // pass, which must announce itself on the LSP log channel.
    fs::write(live.path(BETA_FILE), unrelated_csharp())?;
    let message = message_of_type(
        &live.frames,
        "window/logMessage",
        CHANGE_TIMEOUT,
        LOG_LEVEL_INFO,
        "an analysis-pass log must be Info (LSP MessageType 3)",
    )?;
    ensure!(
        message.contains("Deslop") && message.contains("pass") && message.contains("removed"),
        "the analysis-pass log must name Deslop, the pass, and its cluster delta so the \
         console shows real activity: {message}"
    );
    Ok(())
}

/// [LIVE-WATCHER] [PRINCIPLES-LIVE-IS-REACTIVE]
/// Pure-fs edits — without any LSP `didChangeWatchedFiles`
/// notification — must each push a `deslop/reportChanged` so AI agents
/// editing files outside the editor still drive the VSIX tree update
/// ([VSIX-REACTIVITY-TREE]). Two consecutive saves of the same path
/// must both surface as separate notifications; the watcher's batch
/// dedup guard must not silently swallow the second save.
#[test]
fn report_changed_fires_for_each_external_save_of_the_same_path() -> Result<()> {
    let live = LiveFixture::open_with_clusters(CSHARP_FIXTURE)?;

    // First external save: rewrite Beta.cs to break the duplication.
    let first = live.save_awaiting_change(BETA_FILE, unrelated_csharp())?;
    let first_generation = json_u64(&first, NOTIFIED_GENERATION)?;

    // Second external save of the same path: rewrite again to introduce a
    // different unique body. The watcher's dedup guard previously dropped
    // every event after the first one for any given path, so the LSP would
    // never push reportChanged again — exactly the "tree freezes" symptom
    // the user reported.
    let second = live.save_awaiting_change(BETA_FILE, second_unrelated_csharp())?;
    let second_generation = json_u64(&second, NOTIFIED_GENERATION)?;
    ensure!(
        second_generation > first_generation,
        "second save on the same path must yield a strictly newer generation \
         (first={first_generation}, second={second_generation})",
    );
    Ok(())
}

/// [LIVE-WATCHER] A pure-fs edit to a Dart file must drive the live
/// loop exactly like C#/Rust/Python. The watcher's extension filter
/// must cover every registered `LanguageParser`; a `.dart` save with
/// no LSP notification must still push `deslop/reportChanged`.
#[test]
fn report_changed_fires_for_external_save_of_dart_file() -> Result<()> {
    let live = LiveFixture::open_with_clusters(DART_FIXTURE)?;

    // Pure external save: rewrite beta.dart on disk to break the clone
    // pair. No didChangeWatchedFiles is sent — only the filesystem
    // watcher can deliver this event to the scheduler.
    let changed = live.save_awaiting_change(DART_BETA_FILE, unrelated_dart())?;
    ensure!(
        json_u64(&changed, NOTIFIED_REMOVED)? > 0,
        "external .dart save must remove the broken clone cluster"
    );
    Ok(())
}

/// [CI-DESLOP] Issue #194: the live LSP surface must push a single
/// non-blocking warning when the measured duplication smashes the
/// `.deslop.toml [threshold] max_duplication_percent` budget, and the
/// resolved verdict must ride `RepoMetrics.threshold` so the DUPLICATION
/// panel can display the gate. The threshold stays a CLI gate — on the
/// live surface it only drives this informational `window/showMessage`
/// and the read-only `RepoMetrics.threshold` verdict, never suppression,
/// ranking, or any other live behaviour. The breach is confirmed up
/// front so the test can only fail because the warning is missing, not
/// because the fixture is clean.
#[test]
fn threshold_breach_pushes_non_blocking_warning_on_startup() -> Result<()> {
    let workspace = copy_fixture(CSHARP_FIXTURE)?;
    fs::write(
        workspace.path().join(".deslop.toml"),
        format!("[threshold]\nmax_duplication_percent = {BREACH_BUDGET_PERCENT:.1}\n"),
    )?;
    let mut live = LiveFixture::on_workspace(workspace)?;
    let measured = json_f64(&live.initial, "/result/metrics/duplication_percent")?;
    ensure!(
        measured > BREACH_BUDGET_PERCENT,
        "fixture + config must smash the {BREACH_BUDGET_PERCENT}% budget so a missing warning is the only gap (measured {measured}%)"
    );
    // The live render path must resolve the .deslop.toml gate onto
    // RepoMetrics.threshold so the LSP/MCP DUPLICATION panel can show it —
    // not only the CLI. Before this fix this stayed source="none".
    let threshold = at_pointer(&live.initial, "/result/metrics/threshold");
    ensure!(
        at_pointer(threshold, "/source") == "config",
        "the live threshold must be sourced from .deslop.toml config: {threshold}"
    );
    ensure!(
        at_pointer(threshold, "/breached") == true,
        "a smashed {BREACH_BUDGET_PERCENT}% budget must mark the live threshold breached: {threshold}"
    );
    ensure!(
        at_pointer(threshold, "/percent") == BREACH_BUDGET_PERCENT,
        "the live threshold must carry the configured {BREACH_BUDGET_PERCENT}% gate: {threshold}"
    );

    write_frame(
        &mut live.stdin,
        &notification("initialized", &serde_json::json!({}))?,
    )?;
    let message = message_of_type(
        &live.frames,
        "window/showMessage",
        WARNING_TIMEOUT,
        SHOW_LEVEL_WARNING,
        "a smashed budget must surface as a non-blocking Warning (type 2)",
    )?;
    ensure!(
        message.contains("smashed") && message.contains("5%") && message.contains(".deslop.toml"),
        "the warning must name the smashed 5% threshold and its .deslop.toml source: {message}"
    );
    Ok(())
}

/// Replacement Dart body with no duplicated logic.
fn unrelated_dart() -> &'static str {
    "String describe(String name) {\n  return 'value: ' + name;\n}\n"
}

/// Replacement content with no duplicated method body.
fn unrelated_csharp() -> &'static str {
    "public class Beta {\n    public string Name() {\n        return \"unique\";\n    }\n}\n"
}

/// Second replacement body for the back-to-back saves test above.
fn second_unrelated_csharp() -> &'static str {
    "public class Beta {\n    public string Description() {\n        return \"distinct\";\n    }\n}\n"
}

/// A live server on a copied workspace, past the handshake, with its frames
/// decoded on a background thread and its first `deslop/reportGet` in hand.
/// Field order is drop order: stdin closes first so the server sees EOF,
/// the guard then reaps it, and only then does the workspace go.
pub(crate) struct LiveFixture {
    /// The child's stdin, held open for the server's lifetime.
    pub stdin: ChildStdin,
    /// Decoded server frames.
    pub frames: Receiver<FrameResult>,
    /// The first `deslop/reportGet` response.
    pub initial: serde_json::Value,
    /// Reaps the child on drop.
    _guard: LspGuard,
    /// The copied workspace; deleted on drop.
    pub workspace: tempfile::TempDir,
}

impl LiveFixture {
    /// Copies `fixture`, starts a guarded server on it, completes the
    /// handshake, and reads the first report.
    pub fn open(fixture: &str) -> Result<Self> {
        Self::on_workspace(copy_fixture(fixture)?)
    }

    /// As [`Self::open`], requiring the first report to hold duplicate
    /// clusters so a later "nothing was removed" can only be the server's.
    pub fn open_with_clusters(fixture: &str) -> Result<Self> {
        let live = Self::open(fixture)?;
        ensure!(
            cluster_count(&live.initial) > 0,
            "{fixture} fixture must start with duplicate clusters"
        );
        Ok(live)
    }

    /// Starts a guarded server on the already-prepared `workspace`,
    /// completes the handshake, and reads the first report.
    pub fn on_workspace(workspace: tempfile::TempDir) -> Result<Self> {
        let (guard, stdin, frames, initial) = spawn_lsp_with_initial_report(workspace.path())?;
        Ok(Self {
            stdin,
            frames,
            initial,
            _guard: guard,
            workspace,
        })
    }

    /// The path of `file` inside the workspace.
    pub fn path(&self, file: &str) -> PathBuf {
        self.workspace.path().join(file)
    }

    /// Saves `file` inside the workspace with `text` and returns the
    /// `deslop/reportChanged` the watcher must push for it.
    pub fn save_awaiting_change(&self, file: &str, text: &str) -> Result<serde_json::Value> {
        fs::write(self.path(file), text)?;
        recv_method(&self.frames, REPORT_CHANGED, CHANGE_TIMEOUT)
    }

    /// Writes `text` to `file`, tells the server through
    /// `workspace/didChangeWatchedFiles` as a client does, and waits for the
    /// resulting `deslop/reportChanged`.
    pub fn save_notifying_change(&mut self, file: &str, text: &str) -> Result<serde_json::Value> {
        let path = self.path(file);
        fs::write(&path, text)?;
        write_frame(&mut self.stdin, &watched_file_changed(&path)?)?;
        recv_method(&self.frames, REPORT_CHANGED, CHANGE_TIMEOUT)
    }

    /// The current published generation without requesting a scan.
    pub fn generation(&mut self) -> Result<u64> {
        generation(&mut self.stdin, &self.frames)
    }

    /// Sends `method` and returns the paired response frame.
    pub fn call(&mut self, method: &str, params: &serde_json::Value) -> Result<serde_json::Value> {
        request_response(&mut self.stdin, &self.frames, method, params)
    }

    /// Waits for a `deslop/reportChanged` strictly newer than `previous`.
    pub fn changed_after(&self, previous: u64) -> Result<u64> {
        changed_after(&self.frames, previous)
    }
}

/// Requests the current live report over a frame channel.
pub(crate) fn report_get(
    stdin: &mut ChildStdin,
    frames: &Receiver<FrameResult>,
) -> Result<serde_json::Value> {
    request_response(stdin, frames, "deslop/reportGet", &serde_json::json!({}))
}

/// Drives the `initialize` handshake over a frame channel.
fn frame_handshake(stdin: &mut ChildStdin, frames: &Receiver<FrameResult>) -> Result<()> {
    let (init_id, init) = initialize_request()?;
    let _init = send_and_recv_frame(stdin, frames, init_id, &init)?;
    Ok(())
}

/// Spawns a guarded LSP, starts its frame reader, completes the handshake, and
/// returns the guard, stdin, frame channel, and the initial `deslop/reportGet`.
fn spawn_lsp_with_initial_report(
    workspace: &Path,
) -> Result<(
    LspGuard,
    ChildStdin,
    Receiver<FrameResult>,
    serde_json::Value,
)> {
    let (guard, mut stdin, stdout) = spawn_lsp_guarded(workspace)?;
    let frames = spawn_frame_reader(stdout);
    frame_handshake(&mut stdin, &frames)?;
    let initial = report_get(&mut stdin, &frames)?;
    Ok((guard, stdin, frames, initial))
}

/// Reads frames on a background thread so tests can time out waiting
/// for notifications without blocking forever on stdout.
pub(crate) fn spawn_frame_reader(mut stdout: BufReader<ChildStdout>) -> Receiver<FrameResult> {
    let (tx, rx) = mpsc::channel();
    let _reader = std::thread::spawn(move || loop {
        let frame = read_frame(&mut stdout).map_err(|error| error.to_string());
        if tx.send(frame).is_err() {
            break;
        }
    });
    rx
}

/// Sends a request and waits for the matching response from a frame channel.
fn send_and_recv_frame(
    stdin: &mut ChildStdin,
    frames: &Receiver<FrameResult>,
    id: i64,
    payload: &str,
) -> Result<serde_json::Value> {
    write_frame(stdin, payload)?;
    recv_response(frames, id, CHANGE_TIMEOUT)
}

/// Builds, sends, and receives a JSON-RPC request.
pub(crate) fn request_response(
    stdin: &mut ChildStdin,
    frames: &Receiver<FrameResult>,
    method: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value> {
    let (id, payload) = request(method, params)?;
    send_and_recv_frame(stdin, frames, id, &payload)
}

/// Waits until a response with `id` arrives.
fn recv_response(
    frames: &Receiver<FrameResult>,
    id: i64,
    timeout: Duration,
) -> Result<serde_json::Value> {
    let deadline = deadline_after(timeout)?;
    loop {
        let frame = recv_next(frames, deadline, &format!("response id {id}"))?;
        if frame.get("id").and_then(serde_json::Value::as_i64) == Some(id) {
            return Ok(frame);
        }
    }
}

/// The next `method` notification within `timeout`, required to carry
/// `level` for `why`; returns its message text.
fn message_of_type(
    frames: &Receiver<FrameResult>,
    method: &str,
    timeout: Duration,
    level: u64,
    why: &str,
) -> Result<String> {
    let frame = recv_method(frames, method, timeout)?;
    let message_type = json_u64(&frame, "/params/type")?;
    ensure!(message_type == level, "{why}, got {message_type}: {frame}");
    Ok(json_str(&frame, "/params/message")?.to_owned())
}

/// Waits until a notification with `method` arrives.
pub(crate) fn recv_method(
    frames: &Receiver<FrameResult>,
    method: &str,
    timeout: Duration,
) -> Result<serde_json::Value> {
    let deadline = deadline_after(timeout)?;
    loop {
        let frame = recv_next(frames, deadline, method)?;
        if frame.get("method").and_then(serde_json::Value::as_str) == Some(method) {
            return Ok(frame);
        }
    }
}

fn deadline_after(timeout: Duration) -> Result<Instant> {
    Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| anyhow!("timeout duration is too large"))
}

/// Receives one frame before `deadline`.
fn recv_next(
    frames: &Receiver<FrameResult>,
    deadline: Instant,
    label: &str,
) -> Result<serde_json::Value> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    ensure!(!remaining.is_zero(), "timed out waiting for {label}");
    let frame = frames
        .recv_timeout(remaining)
        .map_err(|_error| anyhow!("timed out waiting for {label}"))?;
    frame.map_err(|error| anyhow!(error))
}

/// The current published generation, read from `report/delta` over
/// `[0, now]` without requesting a scan.
pub(crate) fn generation(stdin: &mut ChildStdin, frames: &Receiver<FrameResult>) -> Result<u64> {
    let params = serde_json::json!({ (SINCE_GENERATION): ZERO_GENERATION });
    json_u64(
        &request_response(stdin, frames, REPORT_DELTA, &params)?,
        DELTA_GENERATION,
    )
}

/// Awaits a `deslop/reportChanged` with a generation strictly newer than
/// `previous`, within [`REPORT_TIMEOUT`]; re-announcements of the current
/// generation (buffer acknowledgements) are skipped.
pub(crate) fn changed_after(frames: &Receiver<FrameResult>, previous: u64) -> Result<u64> {
    let deadline = Instant::now()
        .checked_add(REPORT_TIMEOUT)
        .ok_or_else(|| anyhow!("deadline overflow"))?;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let frame = recv_method(frames, REPORT_CHANGED, remaining)?;
        let next = json_u64(&frame, NOTIFIED_GENERATION)?;
        if next > previous {
            return Ok(next);
        }
    }
}

/// Builds the notification set VS Code sends during normal operation.
fn normal_vscode_notifications(path: &Path) -> Result<Vec<String>> {
    let uri = deslop_lsp::backend::path_to_uri(path)
        .ok_or_else(|| anyhow!("path is not absolute: {}", path.display()))?;
    Ok(vec![
        notification("initialized", &serde_json::json!({}))?,
        notification(
            "workspace/didChangeConfiguration",
            &serde_json::json!({ "settings": {} }),
        )?,
        notification(
            "workspace/didChangeWatchedFiles",
            &serde_json::json!({ "changes": [{ "uri": uri.as_str(), "type": 2 }] }),
        )?,
        notification(
            "textDocument/didOpen",
            &serde_json::json!({
                "textDocument": {
                    "uri": uri.as_str(),
                    "languageId": "csharp",
                    "version": 1,
                    "text": fs::read_to_string(path)?
                }
            }),
        )?,
        notification(
            "textDocument/didClose",
            &serde_json::json!({ "textDocument": { "uri": uri.as_str() } }),
        )?,
    ])
}

/// Stops the child process and returns stderr. Takes `stdin` so the server
/// ends on EOF rather than a signal — a signalled child writes no coverage
/// profile, so killing it here would discard everything it executed.
fn shutdown_and_read_stderr(
    mut child: Child,
    stdin: ChildStdin,
    mut stderr: ChildStderr,
) -> Result<String> {
    let _status = deslop_test_support::reap::reap_with_stdin(&mut child, stdin);
    let mut text = String::new();
    let _read = stderr.read_to_string(&mut text)?;
    Ok(text)
}

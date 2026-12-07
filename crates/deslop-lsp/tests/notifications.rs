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

#[path = "notifications/frames.rs"]
mod frames;
pub(crate) use frames::*;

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
    let mut live = LiveFixture::open_with_clusters(CSHARP_FIXTURE)?;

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
    let mut live = LiveFixture::open_with_clusters(DART_FIXTURE)?;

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

//! [LIVE-PASS-KIND] [VSIX-SCAN-STATE-ACCEPTANCE] Against the real binary,
//! a pass the watcher starts after the first scan is announced as an
//! update of the files it changed, never as a scan from scratch, and ends
//! `idle`. The startup kinds (cold start `full_scan`, seeded start
//! `update`) are pinned deterministically in `cache_seed` unit tests,
//! where the cold pass is held open.

use std::{
    fs,
    io::BufReader,
    path::Path,
    process::{ChildStdin, ChildStdout},
};

use anyhow::{ensure, Result};
use serde_json::Value;

use super::{break_beta_clone, CSHARP_FIXTURE, UNIQUE_BETA_SOURCE};
use crate::common::{
    at, copy_fixture, handshake, read_frame, reports::wait_for_report, spawn_lsp_guarded,
    spawn_lsp_on_fixture_guarded, watched_file_changed, write_frame,
};

const ANALYSIS_STATE: &str = "deslop/analysisState";
const RUNNING: &str = "running";
const IDLE: &str = "idle";
const UPDATE_PASS: &str = "update";
/// Every watcher edit below rewrites exactly one file.
const ONE_FILE: u64 = 1;
/// The original `Beta.cs` source, restored by the second edit.
const BETA_FILE: &str = "Beta.cs";
const ERRORED: &str = "errored";
const FULL_SCAN_PASS: &str = "full_scan";
const CONFIG_FILE: &str = ".deslop.toml";
/// The trailing `%` is the typo the original report saved.
const BROKEN_CONFIG: &str = "[threshold]\nmax_duplication_percent = 3.5%\n";
const STILL_BROKEN_CONFIG: &str = "[threshold\nmax_duplication_percent = 3.5\n";
const EXCLUDE_BETA_CONFIG: &str = "[defaults]\nexclude = [\"Beta.cs\"]\n";

/// Reads frames until the next `deslop/analysisState` and returns its params.
fn next_state(stdout: &mut BufReader<ChildStdout>) -> Result<Value> {
    loop {
        let frame = read_frame(stdout)?;
        if frame.get("method").and_then(Value::as_str) == Some(ANALYSIS_STATE) {
            return Ok(frame.get("params").cloned().unwrap_or(Value::Null));
        }
    }
}

/// Skips states until the server settles `idle`.
fn wait_idle(stdout: &mut BufReader<ChildStdout>) -> Result<()> {
    while next_state(stdout)?.get("state").and_then(Value::as_str) != Some(IDLE) {}
    Ok(())
}

/// Skips states until the server reports a failure, which must name the config.
fn wait_errored(stdout: &mut BufReader<ChildStdout>, step: &str) -> Result<()> {
    loop {
        let state = next_state(stdout)?;
        if at(&state, "state").as_str() == Some(ERRORED) {
            ensure!(
                at(&state, "message")
                    .as_str()
                    .is_some_and(|message| message.contains(CONFIG_FILE)),
                "{step}: the failure must name the file to fix: {state}"
            );
            return Ok(());
        }
    }
}

/// Waits for the next pass to be announced and asserts it is a scan from
/// scratch. `initialized` repeats the current state, so the failure already
/// seen can arrive a second time first ([LIVE-PASS-KIND]).
fn assert_full_scan(stdout: &mut BufReader<ChildStdout>, step: &str) -> Result<()> {
    let mut state = next_state(stdout)?;
    while at(&state, "state").as_str() == Some(ERRORED) {
        state = next_state(stdout)?;
    }
    ensure!(
        at(&state, "state").as_str() == Some(RUNNING)
            && at(&state, "pass").as_str() == Some(FULL_SCAN_PASS),
        "{step}: saving the config must start the first scan again: {state}"
    );
    Ok(())
}

/// The report's analysed-file and cluster counts.
fn files_and_clusters(report: &Value) -> (Option<u64>, Option<usize>) {
    (
        at(report, "files_analysed").as_u64(),
        at(report, "clusters").as_array().map(Vec::len),
    )
}

/// Asserts the next pass is a one-file update that then settles `idle`.
fn assert_one_file_update(stdout: &mut BufReader<ChildStdout>, edit: &str) -> Result<()> {
    let running = next_state(stdout)?;
    ensure!(
        running.get("state").and_then(Value::as_str) == Some(RUNNING),
        "{edit}: the watcher pass must announce `running` first: {running}"
    );
    ensure!(
        running.get("pass").and_then(Value::as_str) == Some(UPDATE_PASS),
        "{edit}: a pass after the first scan is an update, not a full scan: {running}"
    );
    ensure!(
        running.get("changed_files").and_then(Value::as_u64) == Some(ONE_FILE),
        "{edit}: the update must count the one file it changed: {running}"
    );
    ensure!(
        running
            .get("started_at_ms")
            .and_then(Value::as_u64)
            .is_some_and(|ms| ms > 0),
        "{edit}: the update must carry its start time: {running}"
    );
    let settled = next_state(stdout)?;
    ensure!(
        settled.get("state").and_then(Value::as_str) == Some(IDLE),
        "{edit}: the update must settle `idle` before anything else: {settled}"
    );
    Ok(())
}

/// Restores `Beta.cs` from `original` and tells the server it changed.
fn restore_beta(stdin: &mut ChildStdin, workspace: &Path, original: &[u8]) -> Result<()> {
    let beta = workspace.join(BETA_FILE);
    fs::write(&beta, original)?;
    write_frame(stdin, &watched_file_changed(&beta)?)
}

#[test]
fn watcher_passes_after_the_first_scan_are_one_file_updates() -> Result<()> {
    let (workspace, _guard, mut stdin, mut stdout) = spawn_lsp_on_fixture_guarded(CSHARP_FIXTURE)?;
    let original = fs::read(workspace.path().join(BETA_FILE))?;
    ensure!(
        original != UNIQUE_BETA_SOURCE,
        "the fixture's Beta.cs must start as a clone"
    );
    let _init = handshake(&mut stdin, &mut stdout)?;
    wait_idle(&mut stdout)?;
    break_beta_clone(&mut stdin, workspace.path())?;
    assert_one_file_update(&mut stdout, "breaking the clone")?;
    restore_beta(&mut stdin, workspace.path(), &original)?;
    assert_one_file_update(&mut stdout, "restoring the clone")
}

/// [LIVE-CONFIG-STARTUP] A `.deslop.toml` that is broken when the server
/// starts must not leave it dead: every later save is tried, a still-broken
/// one fails again, and the first readable one publishes a report that obeys it.
#[test]
fn a_config_broken_at_startup_recovers_when_it_is_fixed() -> Result<()> {
    let workspace = copy_fixture(CSHARP_FIXTURE)?;
    let root = fs::canonicalize(workspace.path())?;
    let config = root.join(CONFIG_FILE);
    fs::write(&config, BROKEN_CONFIG)?;
    let (_guard, mut stdin, mut stdout) = spawn_lsp_guarded(&root)?;
    let _initialize = handshake(&mut stdin, &mut stdout)?;
    wait_errored(&mut stdout, "startup")?;

    fs::write(&config, STILL_BROKEN_CONFIG)?;
    assert_full_scan(&mut stdout, "still broken")?;
    wait_errored(&mut stdout, "still broken")?;

    fs::write(&config, EXCLUDE_BETA_CONFIG)?;
    assert_full_scan(&mut stdout, "fixed")?;
    wait_idle(&mut stdout)?;
    let scoped = wait_for_report(&mut stdin, &mut stdout, |_| true)?;
    ensure!(
        files_and_clusters(&scoped) == (Some(1), Some(0)),
        "the fixed config excludes {BETA_FILE}, so one file and no clone remain: {scoped}"
    );

    fs::write(&config, "")?;
    let full = wait_for_report(&mut stdin, &mut stdout, |report| {
        files_and_clusters(report).0 == Some(2)
    })?;
    ensure!(
        files_and_clusters(&full)
            .1
            .is_some_and(|clusters| clusters > 0),
        "re-admitting {BETA_FILE} must report the clone pair again: {full}"
    );
    Ok(())
}

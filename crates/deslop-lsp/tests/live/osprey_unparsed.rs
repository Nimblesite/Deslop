//! [LANG-CAND-OSPREY-UNPARSED] A file that cannot be analysed is skipped,
//! never fatal. Drives the real `deslop-lsp` binary over stdio: the server
//! boots with a malformed `.ospml` on disk, keeps serving, returns the file
//! to the report the moment it parses again, and follows the editor's open
//! buffer instead of the broken disk bytes.

use std::{collections::BTreeSet, fs, path::Path, process::ChildStdin, sync::mpsc::Receiver};

use anyhow::{anyhow, ensure, Result};
use serde_json::{json, Value};

use crate::{
    common::{
        at, copy_fixture, did_open, notification,
        reports::{
            assert_initialize_contract, assert_report_shell, assert_report_shell_without_clusters,
            cluster_paths, report_clusters,
        },
        spawn_lsp_guarded, whole_buffer_change, workspace_file_uri, write_frame, LspGuard,
    },
    notifications::{
        changed_after, generation, report_get, request_response, spawn_frame_reader, FrameResult,
    },
};

/// Decoded protocol frames shared by the live helpers.
type Frames = Receiver<FrameResult>;

/// Two good copies plus a third identical copy, so one broken file still
/// leaves a duplicate pair.
const FIXTURE: &str = "osprey-ml";
const BROKEN_FILE: &str = "alpha.ospml";
const PEER_FILE: &str = "beta.ospml";
const THIRD_COPY: &str = "gamma.ospml";
const ML_LANGUAGE: &str = "osprey-ml";
const MALFORMED_ML: &str = "describe value =\n    if value > then\n        value +\n";
const ML_PARSE_ERROR: &str = "tree-sitter failed to produce a parse tree for osprey-ml";
const DEEP_FILE: &str = "deep.py";
const DEEP_NESTING: usize = 700;
const DEEP_REASON: &str = "python source nests deeper than the 500-level AST depth limit";
const TWO_FILES: u64 = 2;
const THREE_FILES: u64 = 3;
const ZERO_FILES: u64 = 0;
const ONE_CLUSTER: usize = 1;
const ZERO_CLUSTERS: usize = 0;
const FIRST_VERSION: i64 = 1;
const SECOND_VERSION: i64 = 2;
const THIRD_VERSION: i64 = 3;
const INITIALIZE: &str = "initialize";
const DID_CLOSE: &str = "textDocument/didClose";
const RESULT: &str = "result";
const FILES_ANALYSED: &str = "files_analysed";
const FILES_SKIPPED: &str = "files_skipped";
const CLUSTERS: &str = "clusters";
const PATH: &str = "path";
const REASON: &str = "reason";

/// The `initialize` params the real client sends.
fn initialize_params() -> Value {
    json!({
        "processId": null,
        "rootUri": null,
        "capabilities": {}
    })
}

/// Spawns the real server, completes the handshake, asserts the initialize
/// contract, and returns the guard, stdin, frame channel and the first
/// `deslop/reportGet` response frame.
fn spawn_live(root: &Path) -> Result<(LspGuard, std::process::ChildStdin, Frames, Value)> {
    let (guard, mut stdin, stdout) = spawn_lsp_guarded(root)?;
    let frames = spawn_frame_reader(stdout);
    let init = request_response(&mut stdin, &frames, INITIALIZE, &initialize_params())?;
    assert_initialize_contract(&init);
    let initial = report_get(&mut stdin, &frames)?;
    Ok((guard, stdin, frames, initial))
}

/// Requests the current live report and returns its `result` object.
fn current_report(stdin: &mut ChildStdin, frames: &Frames) -> Result<Value> {
    let frame = report_get(stdin, frames)?;
    ensure!(
        frame.get("error").is_none(),
        "reportGet returned an error: {frame}"
    );
    Ok(at(&frame, RESULT).clone())
}

/// The report's `files_skipped` entries as `(path, reason)` in report order.
fn skipped_entries(report: &Value) -> Result<Vec<(String, String)>> {
    at(report, FILES_SKIPPED)
        .as_array()
        .ok_or_else(|| anyhow!("report carries no files_skipped array: {report}"))?
        .iter()
        .map(|entry| {
            Ok((
                owned_string(entry, PATH, "path")?,
                owned_string(entry, REASON, "reason")?,
            ))
        })
        .collect()
}

/// The owned string at `pointer` of a skipped entry, which it must carry.
fn owned_string(entry: &Value, pointer: &str, what: &str) -> Result<String> {
    at(entry, pointer)
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("skipped entry has no {what}: {entry}"))
}

/// The first report behind `frame`, required to hold `skipped` and
/// `occurrences` over `analysed` files.
fn assert_initial_state(
    frame: &Value,
    analysed: u64,
    skipped: &[(&str, &str)],
    occurrences: &BTreeSet<String>,
) -> Result<Value> {
    let initial = at(frame, RESULT).clone();
    assert_state(&initial, analysed, skipped, occurrences)?;
    Ok(initial)
}

/// Requires the current report to hold the same `skipped` and `occurrences`
/// over `analysed` files as the one before it.
fn assert_state_unchanged(
    stdin: &mut ChildStdin,
    frames: &Frames,
    analysed: u64,
    skipped: &[(&str, &str)],
    occurrences: &BTreeSet<String>,
) -> Result<()> {
    let again = current_report(stdin, frames)?;
    assert_state(&again, analysed, skipped, occurrences)
}

/// Asserts `files_skipped` equals `expected` exactly, in order.
fn assert_skipped(report: &Value, expected: &[(&str, &str)]) -> Result<()> {
    let expected: Vec<(String, String)> = expected
        .iter()
        .map(|(path, reason)| ((*path).to_owned(), (*reason).to_owned()))
        .collect();
    assert_eq!(skipped_entries(report)?, expected, "{report:#}");
    Ok(())
}

/// Asserts the exact analysed count, skip list, cluster count and — when a
/// cluster is expected — its occurrence paths.
fn assert_state(
    report: &Value,
    analysed: u64,
    skipped: &[(&str, &str)],
    occurrences: &BTreeSet<String>,
) -> Result<()> {
    assert_eq!(at(report, FILES_ANALYSED), analysed, "{report:#}");
    assert_skipped(report, skipped)?;
    let clusters = report_clusters(report)?;
    if occurrences.is_empty() {
        assert_eq!(clusters.len(), ZERO_CLUSTERS, "{report:#}");
        return Ok(());
    }
    assert_eq!(clusters.len(), ONE_CLUSTER, "{report:#}");
    let cluster = clusters
        .first()
        .ok_or_else(|| anyhow!("expected one cluster: {report}"))?;
    assert_eq!(cluster_paths(cluster), *occurrences, "{report:#}");
    Ok(())
}

/// A set of workspace-relative occurrence paths.
fn paths(files: &[&str]) -> BTreeSet<String> {
    files.iter().map(|file| (*file).to_owned()).collect()
}

/// Waits for the report the watcher publishes after an edit, checks it
/// against the expected state, and returns it with its generation.
fn settle(
    stdin: &mut ChildStdin,
    frames: &Frames,
    previous: u64,
    analysed: u64,
    skipped: &[(&str, &str)],
    occurrences: &BTreeSet<String>,
) -> Result<(Value, u64)> {
    let next = changed_after(frames, previous)?;
    let report = current_report(stdin, frames)?;
    assert_state(&report, analysed, skipped, occurrences)?;
    Ok((report, next))
}

/// The `textDocument/didClose` for `uri`.
fn did_close(uri: &str) -> Result<String> {
    notification(DID_CLOSE, &json!({ "textDocument": { "uri": uri } }))
}

/// Copies the fixture, adds a third identical copy, and breaks `alpha.ospml`.
fn broken_workspace() -> Result<(tempfile::TempDir, String)> {
    let workspace = copy_fixture(FIXTURE)?;
    let valid = fs::read_to_string(workspace.path().join(PEER_FILE))?;
    fs::write(workspace.path().join(THIRD_COPY), &valid)?;
    fs::write(workspace.path().join(BROKEN_FILE), MALFORMED_ML)?;
    Ok((workspace, valid))
}

/// [LANG-CAND-OSPREY-UNPARSED] One broken `.ospml` never kills the live
/// server, and every later fix, re-break, editor edit and deletion is
/// reflected exactly in `deslop/reportGet`.
#[test]
fn broken_osprey_ml_file_is_skipped_without_killing_the_live_server() -> Result<()> {
    let (workspace, valid) = broken_workspace()?;
    let root = workspace.path();
    let uri = workspace_file_uri(root, BROKEN_FILE)?.to_string();
    let two_good = paths(&[PEER_FILE, THIRD_COPY]);
    let all_three = paths(&[BROKEN_FILE, PEER_FILE, THIRD_COPY]);
    let alpha_skipped = [(BROKEN_FILE, ML_PARSE_ERROR)];
    let no_skips: &[(&str, &str)] = &[];

    let (_guard, mut stdin, frames, initial_frame) = spawn_live(root)?;
    let initial = assert_initial_state(&initial_frame, TWO_FILES, &alpha_skipped, &two_good)?;
    assert_report_shell(&initial, TWO_FILES);
    let mut previous = generation(&mut stdin, &frames)?;

    fs::write(root.join(BROKEN_FILE), &valid)?;
    let (_, next) = settle(
        &mut stdin,
        &frames,
        previous,
        THREE_FILES,
        no_skips,
        &all_three,
    )?;
    previous = next;

    fs::write(root.join(BROKEN_FILE), MALFORMED_ML)?;
    let (broken, next) = settle(
        &mut stdin,
        &frames,
        previous,
        TWO_FILES,
        &alpha_skipped,
        &two_good,
    )?;
    previous = next;

    // Re-saving the same broken text is a no-op pass: the server must stay
    // alive and the report must not move.
    fs::write(root.join(BROKEN_FILE), MALFORMED_ML)?;
    let same = current_report(&mut stdin, &frames)?;
    assert_state(&same, TWO_FILES, &alpha_skipped, &two_good)?;
    assert_eq!(
        at(&same, CLUSTERS),
        at(&broken, CLUSTERS),
        "re-saving identical broken bytes must leave the report unchanged"
    );

    // Each editor notification below flips the buffer between valid and
    // broken text; the report must follow the buffer, not the disk bytes.
    let editor_steps = [
        (
            did_open(&uri, ML_LANGUAGE, FIRST_VERSION, &valid)?,
            THREE_FILES,
            no_skips,
            &all_three,
        ),
        (
            whole_buffer_change(&uri, SECOND_VERSION, MALFORMED_ML)?,
            TWO_FILES,
            &alpha_skipped[..],
            &two_good,
        ),
        (
            whole_buffer_change(&uri, THIRD_VERSION, &valid)?,
            THREE_FILES,
            no_skips,
            &all_three,
        ),
        (did_close(&uri)?, TWO_FILES, &alpha_skipped[..], &two_good),
    ];
    for (frame, analysed, skipped, occurrences) in editor_steps {
        write_frame(&mut stdin, &frame)?;
        let (_, next) = settle(
            &mut stdin,
            &frames,
            previous,
            analysed,
            skipped,
            occurrences,
        )?;
        previous = next;
    }

    fs::remove_file(root.join(BROKEN_FILE))?;
    let _deleted = settle(
        &mut stdin, &frames, previous, TWO_FILES, no_skips, &two_good,
    )?;
    Ok(())
}

/// [LANG-CAND-OSPREY-UNPARSED] A repository of nothing but broken ML still
/// boots and reports zero analysed files, zero clusters, and both skips.
#[test]
fn a_repository_of_only_malformed_osprey_ml_still_boots() -> Result<()> {
    let workspace = copy_fixture(FIXTURE)?;
    for file in [BROKEN_FILE, PEER_FILE] {
        fs::write(workspace.path().join(file), MALFORMED_ML)?;
    }
    let both_skipped = [(BROKEN_FILE, ML_PARSE_ERROR), (PEER_FILE, ML_PARSE_ERROR)];
    let no_clusters = BTreeSet::new();

    let (_guard, mut stdin, frames, initial_frame) = spawn_live(workspace.path())?;
    let initial = assert_initial_state(&initial_frame, ZERO_FILES, &both_skipped, &no_clusters)?;
    assert_report_shell_without_clusters(&initial, ZERO_FILES);
    assert_state_unchanged(&mut stdin, &frames, ZERO_FILES, &both_skipped, &no_clusters)?;
    Ok(())
}

/// [LANG-CAND-OSPREY-UNPARSED] A file nested past the AST depth limit is
/// skipped, named with the depth reason, and the remaining pair still clusters.
#[test]
fn a_too_deep_file_is_skipped_and_the_server_boots() -> Result<()> {
    let workspace = copy_fixture(FIXTURE)?;
    let deep = format!(
        "x = {}1{}\n",
        "[".repeat(DEEP_NESTING),
        "]".repeat(DEEP_NESTING)
    );
    fs::write(workspace.path().join(DEEP_FILE), deep)?;
    let two_good = paths(&[BROKEN_FILE, PEER_FILE]);
    let deep_skipped = [(DEEP_FILE, DEEP_REASON)];

    let (_guard, mut stdin, frames, initial_frame) = spawn_live(workspace.path())?;
    let initial = assert_initial_state(&initial_frame, TWO_FILES, &deep_skipped, &two_good)?;
    assert_report_shell(&initial, TWO_FILES);
    assert_state_unchanged(&mut stdin, &frames, TWO_FILES, &deep_skipped, &two_good)?;
    Ok(())
}

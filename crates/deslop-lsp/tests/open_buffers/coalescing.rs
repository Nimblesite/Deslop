//! [LSP-TRANSPORT-DISPATCH] [LIVE-OPEN-BUFFERS] Queued consecutive
//! `textDocument/didChange` notifications for the same open document must
//! coalesce instead of running one full incremental analysis pass per keystroke.
//!
//! Writes a burst of twelve edits in a single `stdin` flush against a real
//! multi-file Rust workspace, then asks for `deslop/reportDelta` (which waits
//! behind every preceding notification via `notifications_before`). Asserts
//! that the final buffer version and clone state are exact while the server
//! ran far fewer than twelve separate analysis generations.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

use crate::common::{
    call, did_open, notification,
    reports::report_clusters,
    session::{copy_rust_tree, DirectLspServer},
    wait_for_report_matching, whole_buffer_change, workspace_file_uri, write_frame,
};

/// Sibling crate directory copied to give each pass realistic work.
const SOURCE_CRATE_REL: &str = "../deslop-core/src";
/// Copied corpus subdirectory inside the temporary workspace.
const CORPUS_DIR: &str = "corpus";
/// Open file edited by the queued `didChange` burst.
const PROBE_FILE: &str = "probe.rs";
/// Sibling file that clones [`CLONE_BODY`] so cluster membership flips cleanly.
const PEER_FILE: &str = "probe_peer.rs";
/// Minimum files expected when the copied corpus finishes cold analysis.
const MIN_CORPUS_FILES: u64 = 100;
/// Number of consecutive `didChange` frames written in one single pipe flush.
const BURST_EDITS: i64 = 12;
/// Number of consecutive incremental range edits followed by a second-file edit.
const INCREMENTAL_BURST_EDITS: i64 = 8;
/// Maximum distinct analysis generations permitted for a single queued burst.
/// Without coalescing the server runs all 12 generations; with coalescing the
/// first in-flight edit plus one coalesced pass runs at most 4 generations.
const MAX_BURST_GENERATIONS: u64 = 4;
/// Maximum generations permitted for the incremental burst plus trailing peer edit.
const MAX_INCREMENTAL_AND_PEER_GENERATIONS: u64 = 5;
/// Initial document version opened via `textDocument/didOpen`.
const INITIAL_VERSION: i64 = 1;
/// Second version written to `probe_peer.rs` right after the incremental burst.
const PEER_UPDATED_VERSION: i64 = 2;
/// Bounds hangs without measuring wall-clock performance.
const WAIT_TIMEOUT: Duration = Duration::from_secs(180);

/// Duplicated function body shared between `probe.rs` and `probe_peer.rs`.
const CLONE_BODY: &str = "\
pub fn shared_burst_probe(items: &[u64], scale: u64) -> u64 {
    let mut total = 0_u64;
    for (idx, &item) in items.iter().enumerate() {
        let weighted = item.saturating_mul(scale.saturating_add(idx as u64));
        total = total.saturating_add(weighted ^ 0x5a5a);
    }
    total.saturating_add(items.len() as u64)
}
";

/// Unique non-duplicated body for intermediate burst versions.
fn unique_body(version: i64) -> String {
    format!(
        "pub fn unique_burst_v{version}(seed: u64) -> u64 {{ seed.wrapping_add({version}_u64) }}\n"
    )
}

/// Builds a multi-file Rust workspace with `probe.rs` + `probe_peer.rs`.
fn build_burst_workspace(root: &Path) -> Result<()> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(SOURCE_CRATE_REL);
    let copied = copy_rust_tree(&source, &root.join(CORPUS_DIR))?;
    ensure!(u64::try_from(copied).unwrap_or(0) >= MIN_CORPUS_FILES);
    fs::write(root.join(PROBE_FILE), CLONE_BODY)?;
    fs::write(root.join(PEER_FILE), CLONE_BODY)?;
    Ok(())
}

/// Serializes `BURST_EDITS` consecutive `didChange` notifications into one buffer
/// so one `write_all` syscall queues them together behind the first pass.
fn encode_did_change_burst(uri: &str) -> Result<Vec<u8>> {
    let mut wire = Vec::new();
    for step in 1..=BURST_EDITS {
        let version = INITIAL_VERSION.saturating_add(step);
        let text = if step == BURST_EDITS {
            format!("{CLONE_BODY}\n{}", unique_body(version))
        } else {
            unique_body(version)
        };
        let frame = whole_buffer_change(uri, version, &text)?;
        write!(wire, "Content-Length: {}\r\n\r\n{frame}", frame.len())?;
    }
    Ok(wire)
}

/// Encodes a single incremental `textDocument/didChange` inserting `text` at `(0, 0)`.
fn prepend_change(uri: &str, version: i64, text: &str) -> Result<String> {
    notification(
        "textDocument/didChange",
        &json!({
            "textDocument": { "uri": uri, "version": version },
            "contentChanges": [{
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 0, "character": 0 }
                },
                "text": text
            }]
        }),
    )
}

/// Serializes `INCREMENTAL_BURST_EDITS` incremental edits on `probe_uri`
/// immediately followed by a whole-buffer edit on `peer_uri` in one flush.
fn encode_incremental_and_peer_burst(
    probe_uri: &str,
    start_version: i64,
    peer_uri: &str,
) -> Result<Vec<u8>> {
    let mut wire = Vec::new();
    for step in 1..=INCREMENTAL_BURST_EDITS {
        let version = start_version.saturating_add(step);
        let frame = prepend_change(probe_uri, version, &unique_body(version))?;
        write!(wire, "Content-Length: {}\r\n\r\n{frame}", frame.len())?;
    }
    let peer_frame = whole_buffer_change(
        peer_uri,
        PEER_UPDATED_VERSION,
        &unique_body(PEER_UPDATED_VERSION),
    )?;
    write!(
        wire,
        "Content-Length: {}\r\n\r\n{peer_frame}",
        peer_frame.len()
    )?;
    Ok(wire)
}

/// Checks `analysed_buffers` reports `expected_version` for `file_name`.
fn assert_analysed_version(buffers: &Value, file_name: &str, expected_version: i64) -> Result<()> {
    let entries = buffers
        .as_array()
        .context("analysed_buffers must be an array")?;
    let found = entries.iter().any(|entry| {
        entry
            .get("path")
            .and_then(Value::as_str)
            .is_some_and(|path| path.ends_with(file_name))
            && entry.get("version").and_then(Value::as_i64) == Some(expected_version)
    });
    ensure!(
        found,
        "expected analysed_buffers to report {file_name} at version {expected_version}, got {buffers}"
    );
    Ok(())
}

/// Returns whether any occurrence in `occs` belongs to `file_name`.
fn has_occurrence_file(occs: &[Value], file_name: &str) -> bool {
    occs.iter()
        .any(|occ| occ.get("path").and_then(Value::as_str) == Some(file_name))
}

/// Returns whether the published report contains a `probe.rs`/`probe_peer.rs` clone.
fn has_probe_peer_clone(report: &Value) -> Result<bool> {
    Ok(report_clusters(report)?.iter().any(|cluster| {
        let occs = cluster
            .get("occurrences")
            .and_then(Value::as_array)
            .map_or_default(Vec::as_slice);
        has_occurrence_file(occs, PROBE_FILE) && has_occurrence_file(occs, PEER_FILE)
    }))
}

/// Sends `burst` in one flush and asserts final versions, clone membership, and pass ceiling.
fn run_burst_and_assert(
    server: &mut DirectLspServer,
    burst: &[u8],
    expected_versions: &[(&str, i64)],
    expect_clone: bool,
    max_passes: u64,
    label: &str,
) -> Result<()> {
    let (before_gen, _) = server.generation_and_buffers()?;
    server.stdin.write_all(burst)?;
    server.stdin.flush()?;
    let (after_gen, buffers) = server.generation_and_buffers()?;
    for &(file_name, version) in expected_versions {
        assert_analysed_version(&buffers, file_name, version)?;
    }
    let response = call(
        &mut server.stdin,
        &mut server.stdout,
        "deslop/reportGet",
        &json!({}),
    )?;
    let payload = response.get("result").context("reportGet missing result")?;
    ensure!(
        has_probe_peer_clone(payload)? == expect_clone,
        "{label}: expected probe/peer clone presence = {expect_clone}"
    );
    let passes = after_gen.saturating_sub(before_gen);
    ensure!(
        passes <= max_passes,
        "{label}: queued burst ran {passes} full analysis passes (limit {max_passes})"
    );
    Ok(())
}

#[test]
fn queued_did_change_burst_coalesces_passes_while_preserving_final_version() -> Result<()> {
    let dir = tempfile::tempdir()?;
    build_burst_workspace(dir.path())?;
    let mut server = DirectLspServer::spawn_clean_env(dir.path())?;
    let _cold = wait_for_report_matching(
        &mut server.stdin,
        &mut server.stdout,
        WAIT_TIMEOUT,
        |report| {
            report
                .get("files_analysed")
                .and_then(Value::as_u64)
                .is_some_and(|count| count >= MIN_CORPUS_FILES)
        },
    )?;

    let uri = workspace_file_uri(dir.path(), PROBE_FILE)?;
    write_frame(
        &mut server.stdin,
        &did_open(uri.as_str(), "rust", INITIAL_VERSION, CLONE_BODY)?,
    )?;
    let final_version = INITIAL_VERSION.saturating_add(BURST_EDITS);
    let burst = encode_did_change_burst(uri.as_str())?;
    run_burst_and_assert(
        &mut server,
        &burst,
        &[(PROBE_FILE, final_version)],
        true,
        MAX_BURST_GENERATIONS,
        "whole-buffer 12-edit burst",
    )?;

    let peer_uri = workspace_file_uri(dir.path(), PEER_FILE)?;
    write_frame(
        &mut server.stdin,
        &did_open(peer_uri.as_str(), "rust", INITIAL_VERSION, CLONE_BODY)?,
    )?;
    let inc_final_version = final_version.saturating_add(INCREMENTAL_BURST_EDITS);
    let inc_burst =
        encode_incremental_and_peer_burst(uri.as_str(), final_version, peer_uri.as_str())?;
    run_burst_and_assert(
        &mut server,
        &inc_burst,
        &[
            (PROBE_FILE, inc_final_version),
            (PEER_FILE, PEER_UPDATED_VERSION),
        ],
        false,
        MAX_INCREMENTAL_AND_PEER_GENERATIONS,
        "incremental 8-edit + trailing peer burst",
    )
}

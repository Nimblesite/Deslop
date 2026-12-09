//! [LIVE-CPU-CAUSE-EDIT-PASS] [LSP-TRANSPORT-DISPATCH] Queued consecutive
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
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::Duration,
};

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

use crate::common::{
    call, did_open, handshake, json_u64, notification, reports::report_clusters,
    session::take_stdin_stdout, wait_for_report_matching, whole_buffer_change, workspace_file_uri,
    write_frame,
};

/// Sibling crate directory copied to give each pass realistic work.
const SOURCE_CRATE_REL: &str = "../deslop-core/src";
/// Copied corpus subdirectory inside the temporary workspace.
const CORPUS_DIR: &str = "corpus";
/// Open file edited by the queued `didChange` burst.
const PROBE_FILE: &str = "probe.rs";
/// Sibling file that clones [`CLONE_BODY`] so cluster membership flips cleanly.
const PEER_FILE: &str = "probe_peer.rs";
/// Rust source extension copied from [`SOURCE_CRATE_REL`].
const RUST_EXT: &str = "rs";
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

/// Recursively copies `.rs` files from `source` into `dest`.
fn copy_rs(source: &Path, dest: &Path) -> Result<usize> {
    fs::create_dir_all(dest)?;
    let mut count = 0_usize;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            count = count.saturating_add(copy_rs(&path, &target)?);
        } else if path.extension().and_then(std::ffi::OsStr::to_str) == Some(RUST_EXT) {
            let _bytes = fs::copy(&path, &target)?;
            count = count.saturating_add(1);
        }
    }
    Ok(count)
}

/// Builds a multi-file Rust workspace with `probe.rs` + `probe_peer.rs`.
fn build_burst_workspace(root: &Path) -> Result<()> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(SOURCE_CRATE_REL);
    let copied = copy_rs(&source, &root.join(CORPUS_DIR))?;
    ensure!(u64::try_from(copied).unwrap_or(0) >= MIN_CORPUS_FILES);
    fs::write(root.join(PROBE_FILE), CLONE_BODY)?;
    fs::write(root.join(PEER_FILE), CLONE_BODY)?;
    Ok(())
}

/// Guarded `deslop-lsp` child reaped on drop.
struct BurstServer {
    stdin: ChildStdin,
    stdout: std::io::BufReader<ChildStdout>,
    child: Child,
}

impl Drop for BurstServer {
    fn drop(&mut self) {
        let _status = deslop_test_support::reap::reap(&mut self.child);
    }
}

impl BurstServer {
    fn spawn(root: &Path) -> Result<Self> {
        let mut child = Command::new(assert_cmd::cargo::cargo_bin("deslop-lsp"))
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("spawn deslop-lsp")?;
        let (mut stdin, mut stdout) = take_stdin_stdout(&mut child)?;
        let _init = handshake(&mut stdin, &mut stdout)?;
        Ok(Self {
            stdin,
            stdout,
            child,
        })
    }

    fn generation_and_buffers(&mut self) -> Result<(u64, Value)> {
        let response = call(
            &mut self.stdin,
            &mut self.stdout,
            "deslop/reportDelta",
            &json!({ "since_generation": 0 }),
        )?;
        let generation = json_u64(&response, "/result/to_generation")?;
        let buffers = response
            .pointer("/result/analysed_buffers")
            .cloned()
            .unwrap_or(Value::Null);
        Ok((generation, buffers))
    }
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

/// Returns whether the published report contains a `probe.rs`/`probe_peer.rs` clone.
fn has_probe_peer_clone(report: &Value) -> Result<bool> {
    Ok(report_clusters(report)?.iter().any(|cluster| {
        let occs = cluster
            .get("occurrences")
            .and_then(Value::as_array)
            .map_or_default(Vec::as_slice);
        let has_probe = occs
            .iter()
            .any(|occ| occ.get("path").and_then(Value::as_str) == Some(PROBE_FILE));
        let has_peer = occs
            .iter()
            .any(|occ| occ.get("path").and_then(Value::as_str) == Some(PEER_FILE));
        has_probe && has_peer
    }))
}

#[test]
fn queued_did_change_burst_coalesces_passes_while_preserving_final_version() -> Result<()> {
    let dir = tempfile::tempdir()?;
    build_burst_workspace(dir.path())?;
    let mut server = BurstServer::spawn(dir.path())?;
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
    let (before_gen, _) = server.generation_and_buffers()?;

    let burst = encode_did_change_burst(uri.as_str())?;
    server.stdin.write_all(&burst)?;
    server.stdin.flush()?;

    let (after_gen, buffers) = server.generation_and_buffers()?;
    let final_version = INITIAL_VERSION.saturating_add(BURST_EDITS);
    assert_analysed_version(&buffers, PROBE_FILE, final_version)?;
    let final_report = call(
        &mut server.stdin,
        &mut server.stdout,
        "deslop/reportGet",
        &json!({}),
    )?;
    let payload = final_report
        .get("result")
        .context("reportGet missing result")?;
    ensure!(
        has_probe_peer_clone(payload)?,
        "final coalesced report must restore the {PROBE_FILE}/{PEER_FILE} clone"
    );

    let passes = after_gen.saturating_sub(before_gen);
    ensure!(
        passes <= MAX_BURST_GENERATIONS,
        "queued burst of {BURST_EDITS} didChange notifications ran {passes} full analysis passes (limit {MAX_BURST_GENERATIONS}); server must coalesce queued same-document edits"
    );

    let peer_uri = workspace_file_uri(dir.path(), PEER_FILE)?;
    write_frame(
        &mut server.stdin,
        &did_open(peer_uri.as_str(), "rust", INITIAL_VERSION, CLONE_BODY)?,
    )?;
    let (before_inc, _) = server.generation_and_buffers()?;
    let inc_burst =
        encode_incremental_and_peer_burst(uri.as_str(), final_version, peer_uri.as_str())?;
    server.stdin.write_all(&inc_burst)?;
    server.stdin.flush()?;

    let (after_inc, inc_buffers) = server.generation_and_buffers()?;
    let inc_final_version = final_version.saturating_add(INCREMENTAL_BURST_EDITS);
    assert_analysed_version(&inc_buffers, PROBE_FILE, inc_final_version)?;
    assert_analysed_version(&inc_buffers, PEER_FILE, PEER_UPDATED_VERSION)?;
    let post_peer = call(
        &mut server.stdin,
        &mut server.stdout,
        "deslop/reportGet",
        &json!({}),
    )?;
    let post_peer_payload = post_peer
        .get("result")
        .context("post-peer reportGet missing result")?;
    ensure!(
        !has_probe_peer_clone(post_peer_payload)?,
        "trailing {PEER_FILE} edit after incremental burst must remove the {PROBE_FILE}/{PEER_FILE} clone"
    );
    let inc_passes = after_inc.saturating_sub(before_inc);
    ensure!(
        inc_passes <= MAX_INCREMENTAL_AND_PEER_GENERATIONS,
        "queued incremental burst ({INCREMENTAL_BURST_EDITS} edits + 1 peer edit) ran {inc_passes} passes (limit {MAX_INCREMENTAL_AND_PEER_GENERATIONS})"
    );
    Ok(())
}

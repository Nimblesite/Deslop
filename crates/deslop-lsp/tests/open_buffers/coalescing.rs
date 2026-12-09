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
    call, did_open, handshake, json_u64, reports::report_clusters, session::take_stdin_stdout,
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
/// Rust source extension copied from [`SOURCE_CRATE_REL`].
const RUST_EXT: &str = "rs";
/// Minimum files expected when the copied corpus finishes cold analysis.
const MIN_CORPUS_FILES: u64 = 100;
/// Number of consecutive `didChange` frames written in one single pipe flush.
const BURST_EDITS: i64 = 12;
/// Maximum distinct analysis generations permitted for a single queued burst.
/// Without coalescing the server runs all 12 generations; with coalescing the
/// first in-flight edit plus one coalesced pass runs at most 4 generations.
const MAX_BURST_GENERATIONS: u64 = 4;
/// Initial document version opened via `textDocument/didOpen`.
const INITIAL_VERSION: i64 = 1;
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

/// Checks `analysed_buffers` reports `expected_version` for `probe.rs`.
fn assert_analysed_version(buffers: &Value, expected_version: i64) -> Result<()> {
    let entries = buffers
        .as_array()
        .context("analysed_buffers must be an array")?;
    let found = entries.iter().any(|entry| {
        entry
            .get("path")
            .and_then(Value::as_str)
            .is_some_and(|path| path.ends_with(PROBE_FILE))
            && entry.get("version").and_then(Value::as_i64) == Some(expected_version)
    });
    ensure!(
        found,
        "expected analysed_buffers to report {PROBE_FILE} at version {expected_version}, got {buffers}"
    );
    Ok(())
}

/// Checks the published report still contains the `probe.rs`/`probe_peer.rs` clone.
fn assert_probe_clone_present(report: &Value) -> Result<()> {
    let has_probe_pair = report_clusters(report)?.iter().any(|cluster| {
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
    });
    ensure!(
        has_probe_pair,
        "final coalesced report must restore the {PROBE_FILE}/{PEER_FILE} clone"
    );
    Ok(())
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
    assert_analysed_version(&buffers, final_version)?;
    let final_report = call(
        &mut server.stdin,
        &mut server.stdout,
        "deslop/reportGet",
        &json!({}),
    )?;
    let payload = final_report
        .get("result")
        .context("reportGet missing result")?;
    assert_probe_clone_present(payload)?;

    let passes = after_gen.saturating_sub(before_gen);
    ensure!(
        passes <= MAX_BURST_GENERATIONS,
        "queued burst of {BURST_EDITS} didChange notifications ran {passes} full analysis passes (limit {MAX_BURST_GENERATIONS}); server must coalesce queued same-document edits"
    );
    Ok(())
}

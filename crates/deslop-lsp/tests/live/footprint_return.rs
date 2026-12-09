//! [LIVE-SCHEDULER-HEAP-RETURN] Real-binary physical-footprint return test.
//!
//! Spawns the production `deslop-lsp` binary (no `PeakAlloc` interposer and
//! with `MallocSpaceEfficient` stripped from the inherited environment so the
//! binary itself must uphold the contract) against a clean copy of
//! `crates/deslop-core/src`, runs repeated saved edits, withdraws the corpus
//! back to a single file, and asserts that the OS physical footprint
//! (`ri_phys_footprint` on macOS) returns near the fresh one-file baseline.

use std::{
    fs,
    io::BufReader,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::Duration,
};

use anyhow::{anyhow, ensure, Context, Result};
use deslop_core::observe::process_footprint_bytes;
use serde_json::Value;

use crate::common::{
    call, handshake, json_u64, poll_result, reports::report_clusters, session::take_stdin_stdout,
    wait_for_report_matching,
};

/// Single resident probe file kept across corpus withdrawal.
const PROBE_FILE: &str = "probe.rs";
/// Subdirectory holding the copied Rust corpus before withdrawal.
const CORPUS_DIR: &str = "corpus";
/// Sibling crate directory copied into the temporary workspace.
const SOURCE_CRATE_REL: &str = "../deslop-core/src";
/// Rust source file extension copied into the temporary workspace.
const RUST_EXTENSION: &str = "rs";
/// Environment variable stripped so the binary itself must opt in.
const SPACE_EFFICIENT_ENV: &str = "MallocSpaceEfficient";
/// Saved edits applied to the probe file before corpus withdrawal.
const SAVED_EDITS: usize = 6;
/// Minimum analysed files expected when the full corpus loads.
const MIN_LOADED_FILES: u64 = 100;
/// Single-file count expected before loading and after withdrawal.
const SINGLE_FILE_COUNT: u64 = 1;
/// Bounds a hang; never measures performance.
const REPORT_TIMEOUT: Duration = Duration::from_secs(180);
/// One mebibyte in bytes.
#[cfg(target_os = "macos")]
const MIB: u64 = 1024 * 1024;
/// Maximum physical footprint surplus permitted above a fresh one-file server
/// once the large corpus has been withdrawn ([LIVE-SCHEDULER-HEAP-RETURN]).
/// Without space-efficient reclamation macOS xzone strands ~88–150 MiB here;
/// with reclamation the surplus is ~1–5 MiB.
#[cfg(target_os = "macos")]
const MAX_STRANDED_SURPLUS_BYTES: u64 = 24 * MIB;
/// Maximum multiplier by which physical footprint may grow over the cold
/// loaded footprint across steady-state single-file edits (1.5x).
#[cfg(target_os = "macos")]
const MAX_EDIT_GROWTH_NUMERATOR: u64 = 3;
/// Denominator for [`MAX_EDIT_GROWTH_NUMERATOR`].
#[cfg(target_os = "macos")]
const MAX_EDIT_GROWTH_DENOMINATOR: u64 = 2;

/// One live server handle with its child retained for OS footprint reads.
struct MeasuredServer {
    /// Framed LSP request sink (dropped before `child` so EOF closes cleanly).
    stdin: ChildStdin,
    /// Framed LSP response reader.
    stdout: BufReader<ChildStdout>,
    /// Live `deslop-lsp` child process, reaped on drop.
    child: Child,
}

impl Drop for MeasuredServer {
    fn drop(&mut self) {
        let _status = deslop_test_support::reap::reap(&mut self.child);
    }
}

impl MeasuredServer {
    /// Spawns `deslop-lsp` on `workspace` with `MallocSpaceEfficient` removed
    /// from the inherited environment and completes the LSP handshake.
    fn spawn(workspace: &Path) -> Result<Self> {
        let mut child = spawn_clean_env_lsp(workspace)?;
        let (mut stdin, mut stdout) = take_stdin_stdout(&mut child)?;
        let _init = handshake(&mut stdin, &mut stdout)?;
        Ok(Self {
            stdin,
            stdout,
            child,
        })
    }

    /// Waits for a published report whose `files_analysed` satisfies `want`.
    fn wait_files(&mut self, want: impl Fn(u64) -> bool) -> Result<Value> {
        wait_for_report_matching(
            &mut self.stdin,
            &mut self.stdout,
            REPORT_TIMEOUT,
            |report| analysed_files(report).is_some_and(&want),
        )
    }

    /// Queries the server's current generation via `deslop/reportDelta`.
    fn current_generation(&mut self) -> Result<u64> {
        let params = serde_json::json!({ "since_generation": 0 });
        let response = call(
            &mut self.stdin,
            &mut self.stdout,
            "deslop/reportDelta",
            &params,
        )?;
        json_u64(&response, "/result/to_generation")
    }

    /// Waits for the server's generation to advance past `previous`.
    fn wait_generation_after(&mut self, previous: u64) -> Result<u64> {
        poll_result(REPORT_TIMEOUT, || {
            let current = self.current_generation()?;
            Ok((current > previous).then_some(current))
        })?
        .ok_or_else(|| anyhow!("generation did not advance past {previous}"))
    }

    /// Reads the child process's current physical footprint in bytes.
    fn footprint_bytes(&self) -> Option<u64> {
        process_footprint_bytes(self.child.id())
    }
}

/// Spawns `deslop-lsp` with a clean allocator environment so the test pins the
/// production binary rather than the caller's shell.
fn spawn_clean_env_lsp(workspace: &Path) -> Result<Child> {
    Command::new(assert_cmd::cargo::cargo_bin("deslop-lsp"))
        .arg(workspace)
        .env_remove(SPACE_EFFICIENT_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("spawn deslop-lsp")
}

/// Extracts `files_analysed` from a `deslop/reportGet` result.
fn analysed_files(report: &Value) -> Option<u64> {
    report.get("files_analysed").and_then(Value::as_u64)
}

/// Generates distinct valid Rust source for save `version` of [`PROBE_FILE`].
fn probe_source(version: usize) -> String {
    format!(
        "pub fn probe_version_{version}(value: u64) -> u64 {{ value.saturating_mul({version} + 1) }}\n"
    )
}

/// Recursively copies every `.rs` file from `source` into `destination`.
fn copy_rust_tree(source: &Path, destination: &Path) -> Result<usize> {
    fs::create_dir_all(destination)?;
    let mut copied = 0_usize;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copied = copied.saturating_add(copy_rust_tree(&path, &target)?);
        } else if path.extension().and_then(std::ffi::OsStr::to_str) == Some(RUST_EXTENSION) {
            let _bytes = fs::copy(&path, &target)?;
            copied = copied.saturating_add(1);
        }
    }
    Ok(copied)
}

/// Resolves the sibling `crates/deslop-core/src` directory from this crate.
fn source_corpus_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(SOURCE_CRATE_REL)
}

/// Populates `workspace` with `crates/deslop-core/src` plus [`PROBE_FILE`].
fn populate_loaded_workspace(workspace: &Path) -> Result<()> {
    fs::create_dir_all(workspace)?;
    let copied = copy_rust_tree(&source_corpus_root(), &workspace.join(CORPUS_DIR))?;
    ensure!(
        u64::try_from(copied).unwrap_or(0) >= MIN_LOADED_FILES,
        "expected at least {MIN_LOADED_FILES} copied Rust files, found {copied}"
    );
    fs::write(workspace.join(PROBE_FILE), probe_source(0))?;
    Ok(())
}

/// Runs a fresh one-file server and returns its settled physical footprint.
fn measure_fresh_one_file_baseline() -> Result<Option<u64>> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join(PROBE_FILE), probe_source(0))?;
    let mut server = MeasuredServer::spawn(dir.path())?;
    let report = server.wait_files(|count| count == SINGLE_FILE_COUNT)?;
    ensure!(
        report_clusters(&report)?.is_empty(),
        "one-file baseline must report zero duplicate clusters"
    );
    Ok(server.footprint_bytes())
}

/// Drives [`SAVED_EDITS`] saves on [`PROBE_FILE`] and verifies each pass commits.
fn run_saved_edits(server: &mut MeasuredServer, workspace: &Path, start_gen: u64) -> Result<()> {
    let mut generation = start_gen;
    for edit in 1..=SAVED_EDITS {
        fs::write(workspace.join(PROBE_FILE), probe_source(edit))?;
        generation = server.wait_generation_after(generation)?;
    }
    let report = server.wait_files(|count| count >= MIN_LOADED_FILES)?;
    ensure!(
        !report_clusters(&report)?.is_empty(),
        "saved edits must keep the corpus analysed with clusters"
    );
    Ok(())
}

/// Footprint samples collected across a server's lifecycle.
#[derive(Clone, Copy)]
struct FootprintSamples {
    /// Settled physical footprint of a fresh one-file server.
    fresh: Option<u64>,
    /// Physical footprint right after loading the full Rust corpus.
    cold: Option<u64>,
    /// Physical footprint after [`SAVED_EDITS`] single-file saves.
    after_edits: Option<u64>,
    /// Physical footprint after withdrawing the corpus back to one file.
    post_withdraw: Option<u64>,
}

/// Loads the corpus, runs [`SAVED_EDITS`] saves, withdraws the corpus, and
/// returns the lifecycle footprint samples.
fn measure_loaded_edit_withdraw_cycle(fresh: Option<u64>) -> Result<FootprintSamples> {
    let parent = tempfile::tempdir()?;
    let workspace = parent.path().join("loaded");
    populate_loaded_workspace(&workspace)?;
    let mut server = MeasuredServer::spawn(&workspace)?;
    let cold_report = server.wait_files(|count| count >= MIN_LOADED_FILES)?;
    ensure!(
        !report_clusters(&cold_report)?.is_empty(),
        "expected clusters"
    );
    let cold = server.footprint_bytes();
    let start_gen = server.current_generation()?;
    run_saved_edits(&mut server, &workspace, start_gen)?;
    let after_edits = server.footprint_bytes();
    let post_withdraw = withdraw_and_measure(&mut server, &workspace, parent.path())?;
    Ok(FootprintSamples {
        fresh,
        cold,
        after_edits,
        post_withdraw,
    })
}

/// Moves the copied corpus out of `workspace` and measures the settled footprint.
fn withdraw_and_measure(
    server: &mut MeasuredServer,
    workspace: &Path,
    parent: &Path,
) -> Result<Option<u64>> {
    fs::rename(workspace.join(CORPUS_DIR), parent.join("withdrawn"))?;
    let shrunk_report = server.wait_files(|count| count == SINGLE_FILE_COUNT)?;
    ensure!(
        report_clusters(&shrunk_report)?.is_empty(),
        "withdrawn single-file corpus must report zero duplicate clusters"
    );
    Ok(server.footprint_bytes())
}

#[test]
fn physical_footprint_returns_after_saved_edits_and_corpus_withdrawal() -> Result<()> {
    let fresh = measure_fresh_one_file_baseline()?;
    let samples = measure_loaded_edit_withdraw_cycle(fresh)?;
    validate_footprint_readings(samples)?;
    #[cfg(target_os = "macos")]
    assert_footprint_bounds(samples)?;
    Ok(())
}

/// Unwraps one required macOS footprint reading with a descriptive error.
#[cfg(target_os = "macos")]
fn require_sample(sample: Option<u64>, label: &str) -> Result<u64> {
    sample.ok_or_else(|| anyhow!("{label} footprint missing"))
}

/// Enforces physical-footprint return bounds on macOS where xzone otherwise
/// strands freed `MALLOC_SMALL`/`MALLOC_LARGE` segments ([LIVE-SCHEDULER-HEAP-RETURN]).
#[cfg(target_os = "macos")]
fn assert_footprint_bounds(samples: FootprintSamples) -> Result<()> {
    let fresh = require_sample(samples.fresh, "fresh")?;
    let cold = require_sample(samples.cold, "cold")?;
    let after_edits = require_sample(samples.after_edits, "post-edits")?;
    let post_withdraw = require_sample(samples.post_withdraw, "post-withdraw")?;
    let surplus = post_withdraw.saturating_sub(fresh);
    ensure!(
        surplus <= MAX_STRANDED_SURPLUS_BYTES,
        "physical footprint stranded {} MiB above fresh baseline ({} MiB cold -> {} MiB after edits -> {} MiB withdrawn vs {} MiB fresh; limit {} MiB)",
        surplus / MIB, cold / MIB, after_edits / MIB, post_withdraw / MIB, fresh / MIB, MAX_STRANDED_SURPLUS_BYTES / MIB,
    );
    assert_edit_growth_bound(cold, after_edits)
}

/// Verifies steady-state saved edits do not inflate physical footprint past 1.5x cold.
#[cfg(target_os = "macos")]
fn assert_edit_growth_bound(cold: u64, after_edits: u64) -> Result<()> {
    let ceiling = cold
        .saturating_mul(MAX_EDIT_GROWTH_NUMERATOR)
        .saturating_div(MAX_EDIT_GROWTH_DENOMINATOR)
        .saturating_add(MAX_STRANDED_SURPLUS_BYTES);
    ensure!(
        after_edits <= ceiling,
        "steady-state saved edits inflated physical footprint from {} MiB to {} MiB (ceiling {} MiB)",
        cold / MIB,
        after_edits / MIB,
        ceiling / MIB,
    );
    Ok(())
}

/// macOS and Linux expose cross-process accounting. Windows can omit a child
/// reading, but every reading supplied for a running server must be positive.
fn validate_footprint_readings(samples: FootprintSamples) -> Result<()> {
    for (phase, bytes) in [
        ("fresh", samples.fresh),
        ("cold", samples.cold),
        ("post-edits", samples.after_edits),
        ("post-withdraw", samples.post_withdraw),
    ] {
        ensure!(
            matches!(bytes, Some(1..)) || (cfg!(windows) && bytes.is_none()),
            "{phase} has an invalid child-process footprint: {bytes:?}"
        );
    }
    Ok(())
}

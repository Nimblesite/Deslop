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
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{anyhow, ensure, Result};
use deslop_core::observe::process_footprint_bytes;
use serde_json::Value;

use crate::common::{
    poll_result,
    reports::report_clusters,
    session::{copy_rust_tree, DirectLspServer},
    wait_for_report_matching,
};

/// Single resident probe file kept across corpus withdrawal.
const PROBE_FILE: &str = "probe.rs";
/// Subdirectory holding the copied Rust corpus before withdrawal.
const CORPUS_DIR: &str = "corpus";
/// Sibling crate directory copied into the temporary workspace.
const SOURCE_CRATE_REL: &str = "../deslop-core/src";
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

/// Waits for a published report whose `files_analysed` satisfies `want`.
fn wait_files(server: &mut DirectLspServer, want: impl Fn(u64) -> bool) -> Result<Value> {
    wait_for_report_matching(
        &mut server.stdin,
        &mut server.stdout,
        REPORT_TIMEOUT,
        |report| analysed_files(report).is_some_and(&want),
    )
}

/// Waits for the server's generation to advance past `previous`.
fn wait_generation_after(server: &mut DirectLspServer, previous: u64) -> Result<u64> {
    poll_result(REPORT_TIMEOUT, || {
        let (current, _) = server.generation_and_buffers()?;
        Ok((current > previous).then_some(current))
    })?
    .ok_or_else(|| anyhow!("generation did not advance past {previous}"))
}

/// Reads the child process's current physical footprint in bytes.
fn footprint_bytes(server: &DirectLspServer) -> Option<u64> {
    process_footprint_bytes(server.child_id())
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
    let mut server = DirectLspServer::spawn_clean_env(dir.path())?;
    let report = wait_files(&mut server, |count| count == SINGLE_FILE_COUNT)?;
    ensure!(
        report_clusters(&report)?.is_empty(),
        "one-file baseline must report zero duplicate clusters"
    );
    Ok(footprint_bytes(&server))
}

/// Drives [`SAVED_EDITS`] saves on [`PROBE_FILE`] and verifies each pass commits.
fn run_saved_edits(server: &mut DirectLspServer, workspace: &Path, start_gen: u64) -> Result<()> {
    let mut generation = start_gen;
    for edit in 1..=SAVED_EDITS {
        fs::write(workspace.join(PROBE_FILE), probe_source(edit))?;
        generation = wait_generation_after(server, generation)?;
    }
    let report = wait_files(server, |count| count >= MIN_LOADED_FILES)?;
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
    let mut server = DirectLspServer::spawn_clean_env(&workspace)?;
    let cold_report = wait_files(&mut server, |count| count >= MIN_LOADED_FILES)?;
    ensure!(
        !report_clusters(&cold_report)?.is_empty(),
        "expected clusters"
    );
    let cold = footprint_bytes(&server);
    let (start_gen, _) = server.generation_and_buffers()?;
    run_saved_edits(&mut server, &workspace, start_gen)?;
    let after_edits = footprint_bytes(&server);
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
    server: &mut DirectLspServer,
    workspace: &Path,
    parent: &Path,
) -> Result<Option<u64>> {
    fs::rename(workspace.join(CORPUS_DIR), parent.join("withdrawn"))?;
    let shrunk_report = wait_files(server, |count| count == SINGLE_FILE_COUNT)?;
    ensure!(
        report_clusters(&shrunk_report)?.is_empty(),
        "withdrawn single-file corpus must report zero duplicate clusters"
    );
    Ok(footprint_bytes(server))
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

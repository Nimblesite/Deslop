//! [LIVE-SCHEDULER-HEAP-STEADY] [TEST-MEMORY-BINARY] A live session that keeps returning to the same workspace keeps returning to the same heap.
//!
//! Each round edits a file and puts it back, deletes a file and recreates it, and saves it the way editors do (write a temporary copy, rename it over the original). After every round the workspace is byte-for-byte what it was, so any heap a round leaves behind is a leak: a registry entry for a forgotten path, a report generation nobody reads, a cache keyed on content that is gone.
//!
//! The second test runs the same rounds through the [`LiveService`] the LSP serves from, filing each outgoing generation's report for `report/delta` exactly as an editor edit does ([LIVE-DELTA-HISTORY]).
//!
//! The counting global allocator (`peak_alloc`) measures live heap bytes exactly, with no RSS sampling and no sleeps. It is its own test target because a global allocator counts the whole process.

#![cfg(feature = "live")]

use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use anyhow::{anyhow, Context, Result};
use deslop_core::{
    embedding::test_support::StubProvider,
    live::{AnalysisSession, LiveService},
};
use deslop_test_support::memory_fixture::{class_source, write_class as write};
use peak_alloc::PeakAlloc;

mod churn;
mod pass_peak;
mod resting;

/// Counts every live heap byte.
#[global_allocator]
static ALLOCATOR: PeakAlloc = PeakAlloc;

/// The allocator counts the whole process, so its tests take turns.
static MEASURING: Mutex<()> = Mutex::new(());

/// A temporary workspace held for one allocator-measuring test's turn.
struct MeasuredWorkspace {
    _turn: MutexGuard<'static, ()>,
    directory: tempfile::TempDir,
}

impl MeasuredWorkspace {
    /// Takes the allocator test turn and creates an empty workspace.
    fn new() -> Result<Self> {
        let turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
        let directory = tempfile::tempdir().context("tempdir")?;
        Ok(Self {
            _turn: turn,
            directory,
        })
    }

    /// The workspace root.
    fn root(&self) -> &Path {
        self.directory.path()
    }
}

/// Files that stay in the workspace; they duplicate one another, so the report holds a cluster.
const RESIDENT_FILES: [&str; 3] = ["Ledger.cs", "Journal.cs", "Statement.cs"];
/// The file edited and restored every round.
const EDITED_FILE: &str = "Ledger.cs";
/// The file deleted, recreated and rename-saved every round.
const CHURNED_FILE: &str = "Register.cs";
/// The temporary copy an editor writes before renaming it over the original.
const TEMPORARY_COPY: &str = "Register.cs.tmp~";
/// Rounds run before measuring, so caches and history reach their steady size.
const WARM_ROUNDS: u32 = 8;
/// Rounds run between the two measurements; a per-round leak grows with this.
const MEASURED_ROUNDS: u32 = 24;
/// Heap the measured rounds may add in total. Far below one round's worth of retained report, source text and registry entry.
const MAX_GROWTH_BYTES: usize = 4096;
/// Smallest clone the session reports.
const MIN_NODES: u32 = 15;
/// The body every resident file starts with.
const SETTLED: &str = "total = total + amount * 2;";
/// The body the edited file holds for half a round.
const EDITED: &str = "total = total - amount * 3;";

/// Feeds `names` through one pass, as a watcher flush would.
fn apply(session: &mut AnalysisSession, root: &Path, names: &[&str]) -> Result<()> {
    let paths: Vec<_> = names.iter().map(|name| root.join(name)).collect();
    session
        .apply_changes(&paths)
        .map(drop)
        .context("apply changes")
}

/// Feeds `names` through one pass the way an editor edit reaches the LSP:
/// the outgoing generation's report is filed for `report/delta`.
async fn apply_served(service: &LiveService, root: &Path, names: &[&str]) -> Result<()> {
    let session = service.session();
    let mut guard = session.lock().await;
    let (generation, report) = (guard.generation(), guard.report());
    apply(&mut guard, root, names)?;
    drop(guard);
    service.remember_snapshot(generation, report).await;
    Ok(())
}

/// One round that leaves the workspace exactly as it found it; `apply` runs
/// one pass over the named files.
fn round(root: &Path, apply: &mut impl FnMut(&[&str]) -> Result<()>) -> Result<()> {
    write(root, EDITED_FILE, EDITED)?;
    apply(&[EDITED_FILE])?;
    write(root, EDITED_FILE, SETTLED)?;
    apply(&[EDITED_FILE])?;
    fs::remove_file(root.join(CHURNED_FILE)).context("delete")?;
    apply(&[CHURNED_FILE])?;
    write(root, CHURNED_FILE, SETTLED)?;
    apply(&[CHURNED_FILE])?;
    fs::write(root.join(TEMPORARY_COPY), class_source("Register", SETTLED)).context("temp copy")?;
    fs::rename(root.join(TEMPORARY_COPY), root.join(CHURNED_FILE)).context("rename over")?;
    apply(&[TEMPORARY_COPY, CHURNED_FILE])
}

/// Runs `count` rounds straight against the session.
fn rounds(session: &mut AnalysisSession, root: &Path, count: u32) -> Result<()> {
    (0..count).try_for_each(|_| round(root, &mut |names| apply(session, root, names)))
}

/// Runs `count` rounds through the service, on `runtime`.
fn served_rounds(
    runtime: &tokio::runtime::Runtime,
    service: &LiveService,
    root: &Path,
    count: u32,
) -> Result<()> {
    (0..count).try_for_each(|_| {
        round(root, &mut |names| {
            runtime.block_on(apply_served(service, root, names))
        })
    })
}

/// Heap a measured block of numbered rounds leaves held after a warm block of
/// them: the leak figure every steady-heap scenario asserts on.
fn growth_after_warmup(
    (warm, measured): (u32, u32),
    mut round: impl FnMut(u32) -> Result<()>,
) -> Result<usize> {
    (0..warm).try_for_each(&mut round)?;
    let warm_heap = ALLOCATOR.current_usage();
    (warm..warm.saturating_add(measured)).try_for_each(&mut round)?;
    Ok(ALLOCATOR.current_usage().saturating_sub(warm_heap))
}

/// The service the LSP serves from, over a seeded session on `root`.
fn seeded_service(root: &Path) -> Result<LiveService> {
    Ok(LiveService::new(Arc::new(tokio::sync::Mutex::new(
        seeded_session(root)?,
    ))))
}

/// A workspace of identical classes and a session over it.
fn seeded_session(root: &Path) -> Result<AnalysisSession> {
    RESIDENT_FILES
        .iter()
        .chain([&CHURNED_FILE])
        .try_for_each(|name| write(root, name, SETTLED))?;
    let provider = Arc::new(StubProvider::new());
    AnalysisSession::new(root.to_path_buf(), MIN_NODES, false, None, provider).context("session")
}

/// Files analysed, file handles held and clusters reported.
fn shape(session: &AnalysisSession) -> Result<(usize, usize, usize)> {
    let pipeline = session
        .pipeline()
        .ok_or_else(|| anyhow!("no installed pipeline"))?;
    let report = session.report();
    Ok((
        report.files_analysed,
        pipeline.registry().len(),
        report.clusters.len(),
    ))
}

/// Asserts `session` reports the `cold` shape again; `when` says after what.
fn assert_same_shape(
    session: &AnalysisSession,
    cold: (usize, usize, usize),
    when: &str,
) -> Result<()> {
    assert_eq!(shape(session)?, cold, "{when}");
    Ok(())
}

/// Asserts the heap holds no more than the bound above `warm_heap`.
fn assert_heap_steady(warm_heap: usize, rounds: &str, leak: &str) {
    let grown = ALLOCATOR.current_usage().saturating_sub(warm_heap);
    assert!(
        grown <= MAX_GROWTH_BYTES,
        "{rounds} left {grown} more heap bytes held (from {warm_heap}): past the {MAX_GROWTH_BYTES}-byte bound, so {leak}"
    );
}

/// A measured workspace with its seeded session and the cold shape every
/// round must restore.
struct SeededWorkspace {
    workspace: MeasuredWorkspace,
    session: AnalysisSession,
    cold: (usize, usize, usize),
}

/// Measures a fresh workspace of identical classes from cold.
fn seeded_workspace() -> Result<SeededWorkspace> {
    let workspace = MeasuredWorkspace::new()?;
    let session = seeded_session(workspace.root())?;
    let cold = shape(&session)?;
    Ok(SeededWorkspace {
        workspace,
        session,
        cold,
    })
}

#[test]
fn edit_delete_and_rename_save_rounds_return_the_heap_to_where_it_was() -> Result<()> {
    let SeededWorkspace {
        workspace,
        mut session,
        cold,
    } = seeded_workspace()?;
    let root = workspace.root();
    let all_files = RESIDENT_FILES.len() + 1;
    assert_eq!(cold.0, all_files, "cold: every file is analysed");
    assert_eq!(cold.1, all_files, "cold: one handle per file");
    assert!(
        cold.2 >= 1,
        "cold: the identical classes form a cluster, or the rounds analyse nothing"
    );

    rounds(&mut session, root, WARM_ROUNDS)?;
    assert_same_shape(
        &session,
        cold,
        "warm: the same workspace gives the same report",
    )?;
    let warm_heap = ALLOCATOR.current_usage();

    rounds(&mut session, root, MEASURED_ROUNDS)?;
    assert_same_shape(
        &session,
        cold,
        "measured: the same workspace gives the same report",
    )?;
    assert_heap_steady(
        warm_heap,
        "rounds that each restore the workspace",
        "a round leaks",
    );
    Ok(())
}

/// [LIVE-DELTA-HISTORY] The released v0.45.0 LSP filed every outgoing
/// generation's report for `report/delta` and never released one, so a
/// long-running session grew by one whole report per edit.
#[test]
fn served_edit_rounds_release_past_reports_and_return_the_heap_to_where_it_was() -> Result<()> {
    let workspace = MeasuredWorkspace::new()?;
    let root = workspace.root();
    let service = seeded_service(root)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .context("runtime")?;
    let grown = growth_after_warmup((WARM_ROUNDS, MEASURED_ROUNDS), |_| {
        served_rounds(&runtime, &service, root, 1)
    })?;
    assert!(
        grown <= MAX_GROWTH_BYTES,
        "{MEASURED_ROUNDS} served rounds that each restore the workspace left {grown} more heap bytes held: past the {MAX_GROWTH_BYTES}-byte bound, so the LSP keeps every past report"
    );
    drop(workspace);
    Ok(())
}

/// Prefix of the duplicate each round adds under a name no earlier round
/// used. Long, so a ledger entry kept per forgotten name is unmistakable.
const TRANSIENT_PREFIX: &str =
    "TransientCopyWhoseNameIsLongEnoughThatEveryForgottenEntryOutweighsAllocatorNoise";

/// Adds a duplicate under a never-before-seen name, then deletes it: the
/// workspace ends each round as it began; only the departed name is new.
fn transient_round(session: &mut AnalysisSession, root: &Path, round: u32) -> Result<()> {
    let name = format!("{TRANSIENT_PREFIX}{round}.cs");
    write(root, &name, SETTLED)?;
    apply(session, root, &[name.as_str()])?;
    fs::remove_file(root.join(&name)).context("delete transient copy")?;
    apply(session, root, &[name.as_str()])
}

/// [LIVE-SCHEDULER-HEAP-STEADY] A path that joins a cluster and then leaves
/// the workspace leaves nothing behind. The read-path freshness ledger kept
/// the mtime of every path any report ever named, so a session grew by one
/// entry per file that ever came and went (branch switches, generated
/// files, renames).
#[test]
fn files_that_come_and_go_return_the_heap_to_where_it_was() -> Result<()> {
    let SeededWorkspace {
        workspace,
        mut session,
        cold,
    } = seeded_workspace()?;
    let root = workspace.root();
    (0..WARM_ROUNDS).try_for_each(|round| transient_round(&mut session, root, round))?;
    assert_same_shape(&session, cold, "warm: the same files give the same report")?;
    let warm_heap = ALLOCATOR.current_usage();
    (WARM_ROUNDS..WARM_ROUNDS + MEASURED_ROUNDS)
        .try_for_each(|round| transient_round(&mut session, root, round))?;
    assert_same_shape(
        &session,
        cold,
        "measured: the same files give the same report",
    )?;
    assert_heap_steady(
        warm_heap,
        "rounds that each add and delete one uniquely named duplicate",
        "a departed file stays remembered",
    );
    Ok(())
}

/// Prefix of files that sort *before* every resident file, so they splice into
/// the leading signature segment rather than getting their own trailing segment.
const LEADING_BURST_PREFIX: &str = "AlphaBurst";
/// How many leading files enter and leave in one burst.
const LEADING_BURST_FILES: usize = 24;
/// Padding comment size so a retained closed buffer dwarfs allocator noise.
const LARGE_BUFFER_PADDING_BYTES: usize = 65_536;

/// Measured bursts after the warm-up burst; each must leave the heap put.
const MEASURED_BURSTS: usize = 3;

/// Adds `LEADING_BURST_FILES` leading files and grows `EDITED_FILE`, applies,
/// then deletes them and restores it, applying again: the workspace ends on
/// the bytes it started with.
fn burst_and_restore(session: &mut AnalysisSession, root: &Path) -> Result<()> {
    let names: Vec<String> = (0..LEADING_BURST_FILES)
        .map(|index| format!("{LEADING_BURST_PREFIX}{index:02}.cs"))
        .collect();
    let mut touched: Vec<&str> = names.iter().map(String::as_str).collect();
    for name in &touched {
        write(root, name, SETTLED)?;
    }
    write(
        root,
        EDITED_FILE,
        &format!("{SETTLED}\n{EDITED}\n{SETTLED}\n{EDITED}\n{SETTLED}"),
    )?;
    touched.push(EDITED_FILE);
    apply(session, root, &touched)?;
    for name in &names {
        fs::remove_file(root.join(name)).context("delete burst file")?;
    }
    write(root, EDITED_FILE, SETTLED)?;
    apply(session, root, &touched)
}

/// [LIVE-SCHEDULER-HEAP-STEADY] A directory or branch switch that adds files in
/// the middle or front of the sort order and then deletes them, or edits a file
/// inside an exact-sized shard segment and restores it, must return the heap to
/// where it was: neither `CorpusStore::fingerprints` nor non-empty signature
/// segments nor the session's per-file maps nor carried verdict rows may hold
/// peak capacity for good. One warm-up burst lets every worker thread fill its
/// bounded node-kind cache ([LIVE-SCHEDULER-HEAP-STEADY]); every burst after it
/// must leave the heap where that burst found it.
#[test]
fn mid_corpus_burst_and_shard_growth_return_the_heap_to_where_it_was() -> Result<()> {
    let SeededWorkspace {
        workspace,
        mut session,
        cold,
    } = seeded_workspace()?;
    let root = workspace.root();

    rounds(&mut session, root, WARM_ROUNDS)?;
    burst_and_restore(&mut session, root)?;
    assert_same_shape(
        &session,
        cold,
        "warm: the same workspace gives the same report",
    )?;
    let warm_heap = ALLOCATOR.current_usage();

    for burst in 1..=MEASURED_BURSTS {
        burst_and_restore(&mut session, root)?;
        assert_same_shape(
            &session,
            cold,
            &format!("after burst {burst}: the same workspace gives the same report"),
        )?;
        assert_heap_steady(
            warm_heap,
            &format!("burst {burst}: adding and deleting {LEADING_BURST_FILES} leading files plus growing and restoring {EDITED_FILE}"),
            "CorpusStore, session maps or carried verdicts kept peak capacity",
        );
    }
    Ok(())
}

/// [LIVE-OPEN-BUFFERS] [LIVE-SCHEDULER-HEAP-STEADY] Closing a buffer whose
/// edited bytes were saved to disk must release its copy from
/// `analysed_buffers` even when `apply_changes` sees unchanged bytes on disk.
#[test]
fn closing_a_saved_buffer_releases_its_analysed_buffer_copy() -> Result<()> {
    let workspace = MeasuredWorkspace::new()?;
    let root = workspace.root();
    let mut session = seeded_session(root)?;
    rounds(&mut session, root, WARM_ROUNDS)?;

    let target = root.join(EDITED_FILE);
    let original = fs::read_to_string(&target).context("read original")?;
    let padded = format!(
        "{}\n// {}\n",
        class_source("Ledger", EDITED),
        "x".repeat(LARGE_BUFFER_PADDING_BYTES)
    );

    let warm_heap = ALLOCATOR.current_usage();
    let _open = session.open_buffer(&target, padded.clone())?;
    fs::write(&target, &padded).context("save padded file")?;
    let _close = session.close_buffer(&target)?;

    let still_open = deslop_core::live::read_analysed_buffers(&session.analysed_buffers_handle())
        .contains(&target);
    assert!(
        !still_open,
        "closing a saved buffer must drop it from analysed_buffers even when disk bytes match"
    );

    // Restore original content so the workspace returns to its exact baseline.
    fs::write(&target, &original).context("restore original")?;
    apply(&mut session, root, &[EDITED_FILE])?;
    assert_heap_steady(
        warm_heap,
        &format!("opening, saving, closing, and restoring a {LARGE_BUFFER_PADDING_BYTES}B buffer"),
        "a closed buffer stays held",
    );
    drop(workspace);
    Ok(())
}

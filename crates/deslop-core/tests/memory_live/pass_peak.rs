//! [LIVE-SCHEDULER-HEAP-PASS-PEAK] One saved edit's pass may borrow heap only
//! in proportion to what the session holds, never per worker per corpus
//! fingerprint.
//!
//! The workspace is many near-duplicate classes, so the content gate and copy
//! recovery run across many endpoints. The session is warmed by one edit
//! round, then the peak heap of a single-file edit is read against the heap
//! the session holds at rest.

use std::path::Path;

use anyhow::{Context, Result};
use deslop_core::{embedding::test_support::StubProvider, live::AnalysisSession};
use deslop_test_support::memory_fixture::write_class as write;

use super::{apply, MeasuredWorkspace, ALLOCATOR, MIN_NODES};

/// Classes in the workspace.
const CLASS_COUNT: usize = 160;
/// Distinct loop bodies the classes cycle through, so the corpus holds
/// several families of copies rather than one.
const BODIES: [&str; 4] = [
    "total = total + amount * 2;",
    "total = total - amount * 3;",
    "total = total * amount + 7;",
    "total = total + amount / 5;",
];
/// The body the edited class takes for its one edit.
const EDIT: &str = "total = total + amount * 11;";
/// The most heap one edit's pass may borrow, as a percentage of the heap the
/// session holds at rest ([LIVE-SCHEDULER-HEAP-PASS-PEAK]). This 5 MB
/// session's pass borrows about 2.3 times its resting heap, mostly the
/// fixed cost of re-deriving trees and clusters; per-worker memos sized to
/// the corpus would add a full resting heap per worker.
const MAX_PASS_PEAK_PERCENT: usize = 300;
/// Scale for percentages.
const PERCENT: usize = 100;

/// Name of class `index`.
fn class_name(index: usize) -> String {
    format!("Ledger{index}.cs")
}

/// Writes every class and opens a session over them.
fn seeded(root: &Path) -> Result<AnalysisSession> {
    BODIES
        .iter()
        .cycle()
        .take(CLASS_COUNT)
        .enumerate()
        .try_for_each(|(index, body)| write(root, &class_name(index), body))?;
    let provider = std::sync::Arc::new(StubProvider::new());
    AnalysisSession::new(root.to_path_buf(), MIN_NODES, false, None, provider).context("session")
}

/// Edits the first class to `body` and runs its pass.
fn edit(session: &mut AnalysisSession, root: &Path, body: &str) -> Result<()> {
    let name = class_name(0);
    write(root, &name, body)?;
    apply(session, root, &[name.as_str()])
}

#[test]
fn one_edit_pass_borrows_heap_in_proportion_to_the_session() -> Result<()> {
    let workspace = MeasuredWorkspace::new()?;
    let root = workspace.root();
    let mut session = seeded(root)?;
    let clusters = session.report().clusters.len();
    assert!(
        clusters >= BODIES.len(),
        "{clusters} clusters, want one per body"
    );
    edit(&mut session, root, EDIT)?;
    edit(&mut session, root, BODIES[0])?;
    let resting = ALLOCATOR.current_usage();
    ALLOCATOR.reset_peak_usage();
    edit(&mut session, root, EDIT)?;
    let borrowed = ALLOCATOR.peak_usage().saturating_sub(resting);
    assert_eq!(session.report().files_analysed, CLASS_COUNT);
    assert!(
        borrowed.saturating_mul(PERCENT) <= resting.saturating_mul(MAX_PASS_PEAK_PERCENT),
        "one edit borrowed {borrowed} bytes over a {resting}-byte session: past {MAX_PASS_PEAK_PERCENT}%"
    );
    drop(workspace);
    Ok(())
}

/// [LIVE-DELTA-HISTORY] Replaying a generation borrows its history, even when
/// the snapshot carries a large schema that never appears in the delta.
#[tokio::test]
async fn delta_replay_borrows_the_historical_snapshot() -> Result<()> {
    use deslop_core::live::api::LiveApi;
    use std::sync::Arc;

    const SCHEMA_BYTES: usize = 1024 * 1024;
    const DELTA_HEAP_BUDGET: usize = SCHEMA_BYTES / 16;
    let workspace = MeasuredWorkspace::new()?;
    let service = super::seeded_service(workspace.root())?;
    let session = service.session();
    let generation = session.lock().await.generation();
    let mut snapshot = service.report_get().await;
    assert_eq!(snapshot.files_analysed, super::RESIDENT_FILES.len() + 1);
    Arc::make_mut(&mut snapshot).schema_doc = "x".repeat(SCHEMA_BYTES);
    service.remember_snapshot(generation, snapshot).await;
    write(workspace.root(), super::EDITED_FILE, super::EDITED)?;
    super::apply(
        &mut *session.lock().await,
        workspace.root(),
        &[super::EDITED_FILE],
    )?;
    let resting = ALLOCATOR.current_usage();
    ALLOCATOR.reset_peak_usage();
    let delta = service
        .report_delta(generation)
        .await
        .context("edit delta")?;
    let borrowed = ALLOCATOR.peak_usage().saturating_sub(resting);
    assert_eq!(delta.from_generation, generation);
    assert_eq!(delta.to_generation, generation + 1);
    assert!(
        borrowed < DELTA_HEAP_BUDGET,
        "delta replay allocated {borrowed} bytes"
    );
    drop(workspace);
    Ok(())
}

/// Starts a genuine cache-backed session with an enlarged report to measure.
fn large_cached_session(root: &Path, schema_bytes: usize) -> Result<AnalysisSession> {
    use deslop_core::embedding::EmbeddingMode;

    let session = super::seeded_session(root)?;
    session.persist_seed_cache();
    let path = deslop_core::paths::cache_dir(root).join(deslop_core::live::LIVE_REPORT_FILE_NAME);
    let mut report = (*session.report()).clone();
    report.schema_doc = "x".repeat(schema_bytes);
    serde_json::to_writer(std::fs::File::create(path)?, &report)?;
    AnalysisSession::try_seeded_from_cache(
        root.to_owned(),
        MIN_NODES,
        false,
        None,
        std::sync::Arc::new(StubProvider::new()),
        EmbeddingMode::Off,
    )
    .context("reload the large live seed")
}

/// [LIVE-SEED-CACHE] Saving a complete live report borrows only a write buffer.
#[test]
fn saving_a_live_seed_uses_bounded_heap() -> Result<()> {
    const SCHEMA_BYTES: usize = 1024 * 1024;
    const WRITE_HEAP_BUDGET: usize = SCHEMA_BYTES / 8;
    let workspace = MeasuredWorkspace::new()?;
    let root = workspace.root();
    let seeded = large_cached_session(root, SCHEMA_BYTES)?;
    let resting = ALLOCATOR.current_usage();
    ALLOCATOR.reset_peak_usage();
    seeded.persist_seed_cache();
    let borrowed = ALLOCATOR.peak_usage().saturating_sub(resting);
    let path = deslop_core::paths::cache_dir(root).join(deslop_core::live::LIVE_REPORT_FILE_NAME);
    let saved: serde_json::Value =
        serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?;
    drop(workspace);
    assert_eq!(saved, serde_json::to_value(seeded.report().as_ref())?);
    assert!(
        borrowed < WRITE_HEAP_BUDGET,
        "saving the seed borrowed {borrowed} bytes"
    );
    Ok(())
}

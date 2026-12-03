//! [LIVE-SCHEDULER-HEAP-STEADY] [LIVE-CACHE-SEED] [LIVE-EMBEDDING-CONSENT]
//! Whole-session churn: a full refresh per round, a session built and dropped per
//! round, a cache-seeded startup per round, and a selected-model refresh job per
//! round. Whatever a session, a pipeline or a refresh job retained must leave
//! with it.

use std::{
    path::Path,
    sync::{Arc, PoisonError},
    time::Duration,
};

use anyhow::{Context, Result};
use deslop_core::{
    embedding::{test_support::StubProvider, EmbeddingProvider},
    live::{AnalysisSession, LiveService},
    report::Report,
};

use super::{
    super::{
        seeded_session, shape, write, ALLOCATOR, EDITED_FILE, MEASURED_ROUNDS, MEASURING,
        MIN_NODES, RESIDENT_FILES, SETTLED, WARM_ROUNDS,
    },
    assert_steady,
};

/// Sessions constructed and dropped in turn: a session's own heap, including
/// its grammars and caches, must leave with it.
/// Replaces the whole pipeline with a fresh full pass.
fn refresh_cycle(session: &mut AnalysisSession, _root: &Path, _round: u32) -> Result<()> {
    session.refresh_full().map(drop).context("refresh full")
}

/// [LSP-COMMANDS] `deslop.lsp.refreshReport` builds a new pipeline every call;
/// the pipeline it replaces, with its corpus store, pair ledger and parsers,
/// must be released once the new report is published.
#[test]
fn full_refresh_rounds_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let mut session = seeded_session(root)?;
    let cold = shape(&session)?;
    let grown = super::heap_growth(&mut session, root, refresh_cycle)?;
    super::assert_steady_shape(&mut session, cold)?;
    assert_steady(
        grown,
        "replace the pipeline with a full refresh",
        MEASURED_ROUNDS,
    );
    Ok(())
}

/// A session built the way `initialize` builds one, over `root`.
fn fresh_session(root: &Path, provider: &Arc<dyn EmbeddingProvider>) -> Result<AnalysisSession> {
    AnalysisSession::new(
        root.to_path_buf(),
        MIN_NODES,
        false,
        None,
        Arc::clone(provider),
    )
    .context("session")
}

/// A workspace holding the resident duplicates and `Register.cs`.
fn resident_root() -> Result<tempfile::TempDir> {
    let workspace = tempfile::tempdir().context("tempdir")?;
    RESIDENT_FILES
        .iter()
        .chain(&["Register.cs"])
        .try_for_each(|name| write(workspace.path(), name, SETTLED))?;
    Ok(workspace)
}

#[test]
fn sessions_built_and_dropped_in_turn_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = resident_root()?;
    let provider: Arc<dyn EmbeddingProvider> = Arc::new(StubProvider::new());
    let build = || fresh_session(workspace.path(), &provider).map(drop);
    (0..WARM_ROUNDS).try_for_each(|_| build())?;
    let warm_heap = ALLOCATOR.current_usage();
    (0..MEASURED_ROUNDS).try_for_each(|_| build())?;
    let grown = ALLOCATOR.current_usage().saturating_sub(warm_heap);
    assert_steady(grown, "construct and drop a whole session", MEASURED_ROUNDS);
    Ok(())
}

/// Seed-window edits each seeded session queues before its pipeline lands.
const SEED_WINDOW_EDITS: u32 = 3;

/// Builds the pipeline a cache-seeded session installs once its cold pass ends.
fn cold_pipeline(
    root: &Path,
    provider: &Arc<dyn EmbeddingProvider>,
) -> Result<(deslop_core::PipelineSession, Report)> {
    let embedding = deslop_core::pipeline::EmbeddingSettings {
        mode: deslop_core::embedding::EmbeddingMode::Off,
        provider: Some(provider.as_ref()),
        batch_yield: None,
        progress: None,
    };
    Ok(deslop_core::PipelineSession::initialise_for_edits(
        root.to_path_buf(),
        MIN_NODES,
        false,
        None,
        embedding,
    )?)
}

/// One cache-seeded startup: seed from the saved report, queue edits in the
/// seed window, install the cold pipeline over them, save the seed, drop.
fn seeded_startup(root: &Path, provider: &Arc<dyn EmbeddingProvider>) -> Result<()> {
    let mut session = AnalysisSession::try_seeded_from_cache(
        root.to_path_buf(),
        MIN_NODES,
        false,
        None,
        Arc::clone(provider),
        deslop_core::embedding::EmbeddingMode::Off,
    )
    .context("seed from the saved report")?;
    (0..SEED_WINDOW_EDITS)
        .try_for_each(|_| session.apply_changes(&[root.join(EDITED_FILE)]).map(drop))?;
    let (pipeline, report) = cold_pipeline(root, provider)?;
    session.install_pipeline(pipeline, report).map(drop)?;
    session.persist_seed_cache();
    Ok(())
}

/// [LIVE-CACHE-SEED] Every editor startup seeds from the saved report, replays
/// the edits queued in the seed window and swaps in the cold pipeline; neither
/// the seeded report, the queued paths nor the replaced pipeline may outlive
/// the session that installed them.
#[test]
fn cache_seeded_startups_in_turn_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let provider: Arc<dyn EmbeddingProvider> = Arc::new(StubProvider::new());
    drop(seeded_session(root)?);
    (0..WARM_ROUNDS).try_for_each(|_| seeded_startup(root, &provider))?;
    let warm_heap = ALLOCATOR.current_usage();
    (0..MEASURED_ROUNDS).try_for_each(|_| seeded_startup(root, &provider))?;
    let grown = ALLOCATOR.current_usage().saturating_sub(warm_heap);
    assert_steady(
        grown,
        "seed from cache, replay seed-window edits, install the cold pipeline",
        MEASURED_ROUNDS,
    );
    Ok(())
}

/// How long one queued refresh has to complete before the test calls it stuck.
const REFRESH_DEADLINE: Duration = Duration::from_secs(30);

/// Rounds the embedding-refresh scenario runs; each is a whole embedding
/// pass that files one more generation into the delta history
/// ([LIVE-DELTA-HISTORY]), so the warm-up fills that window first.
const REFRESH_WARM_ROUNDS: u32 = 10;
const REFRESH_MEASURED_ROUNDS: u32 = 8;

/// A reporter that signals every terminal `Complete` phase of a refresh job.
fn completion_notifier() -> (
    Arc<tokio::sync::Notify>,
    deslop_core::live::EmbeddingProgressReporter,
) {
    let completed = Arc::new(tokio::sync::Notify::new());
    let signal = Arc::clone(&completed);
    let reporter: deslop_core::live::EmbeddingProgressReporter = Arc::new(move |progress| {
        if progress.phase == deslop_core::live::EmbeddingPhase::Complete {
            signal.notify_one();
        }
    });
    (completed, reporter)
}

/// Queues one selected-model refresh and waits for its `Complete` phase.
async fn refresh_job(service: &LiveService, completed: &tokio::sync::Notify) -> Result<()> {
    let provider: Arc<dyn EmbeddingProvider> = Arc::new(StubProvider::new());
    let _queued = service.embedding_set_provider(provider).await?;
    tokio::time::timeout(REFRESH_DEADLINE, completed.notified())
        .await
        .context("embedding refresh completion")?;
    Ok(())
}

/// Queues `rounds` refreshes one after another, each to completion.
async fn jobs(service: &LiveService, completed: &tokio::sync::Notify, rounds: u32) -> Result<()> {
    for _ in 0..rounds {
        refresh_job(service, completed).await?;
    }
    Ok(())
}

/// [LIVE-EMBEDDING-CONSENT] Every selected-model refresh builds a whole
/// pipeline off the session lock and swaps its report in: the finished job,
/// its pipeline and the report it replaced must all go once it completes.
/// Installs the completion reporter, primes, warms past the delta-history
/// window and measures the heap the measured jobs leave behind.
async fn refresh_growth(
    service: &LiveService,
    completed: &tokio::sync::Notify,
    reporter: deslop_core::live::EmbeddingProgressReporter,
) -> Result<usize> {
    service
        .session()
        .lock()
        .await
        .set_embedding_progress_reporter(Some(reporter));
    refresh_job(service, completed).await?;
    let warm_rounds = usize::try_from(REFRESH_WARM_ROUNDS).context("warm rounds fit")?;
    assert!(
        warm_rounds > deslop_core::live::api::DELTA_HISTORY_GENERATIONS,
        "the warm-up must fill the delta-history window before the heap is measured"
    );
    jobs(service, completed, REFRESH_WARM_ROUNDS).await?;
    let warm_heap = ALLOCATOR.current_usage();
    jobs(service, completed, REFRESH_MEASURED_ROUNDS).await?;
    Ok(ALLOCATOR.current_usage().saturating_sub(warm_heap))
}

#[test]
fn embedding_refresh_jobs_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let service = LiveService::new(Arc::new(tokio::sync::Mutex::new(seeded_session(root)?)));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("runtime")?;
    let (completed, reporter) = completion_notifier();
    let grown = runtime.block_on(refresh_growth(&service, &completed, reporter))?;
    assert_steady(
        grown,
        "queue, run and commit a selected-model embedding refresh",
        REFRESH_MEASURED_ROUNDS,
    );
    Ok(())
}

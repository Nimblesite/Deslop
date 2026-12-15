//! Background first-pass analysis and startup state delivery.

use std::{path::PathBuf, sync::Arc, time::Duration};

use crate::client::Client;
use deslop_core::{
    embedding::{EmbeddingMode, EmbeddingProvider},
    live::{
        broadcast_report_changed, AnalysisSession, AnalysisState, ChangeSummary, Clock, LiveError,
        LiveService, ReportChangedNotification, ReportChangedSender, SystemClock,
    },
    EmbeddingSettings, PipelineSession, ReportDelta,
};
use tokio::sync::Mutex;

use crate::notifications::{AnalysisStateLspNotification, ReportChangedLspNotification};

/// Yield delay between embedding batches during the cold refresh.
/// Keeps the live editor responsive while the deferred pass runs.
const LIVE_EMBEDDING_BATCH_SLEEP: Duration = Duration::from_millis(10);

/// [LIVE-CACHE-SEED-READINESS] Retains the startup pass state for late connections.
pub(crate) fn new_startup_state(state: AnalysisState) -> Arc<Mutex<AnalysisState>> {
    Arc::new(Mutex::new(state))
}

/// [LIVE-PASS-KIND] The state of a pass `session` starts now, over
/// `changed_files` files when the count is known.
pub(crate) fn running_now(
    session: &AnalysisSession,
    changed_files: Option<usize>,
) -> AnalysisState {
    session.running_state(now_ms(), changed_files)
}

/// Starts the cold analysis pass without blocking cache-backed queries.
pub(crate) fn spawn_refresh(task: RefreshTask) {
    let _join = tokio::spawn(async move {
        push_initial_state(&task.client, &task.startup_state).await;
        while !finish_refresh(&task, initialise_in_background(&task).await).await
            && restart_after_config_change(&task).await
        {}
    });
}

/// Publishes the cold pass result after background initialization returns,
/// and says whether the session now has a pipeline. A failure counts only
/// while there is none: a scan that a manual refresh has overtaken cannot
/// spoil the results that refresh delivered ([LIVE-CACHE-SEED]).
async fn finish_refresh(
    task: &RefreshTask,
    result: Result<(PipelineSession, deslop_core::Report), LiveError>,
) -> bool {
    let overtaken = !task.session.lock().await.is_seed_only();
    let installed = match result {
        Ok((pipeline, report)) => commit_refresh(task, pipeline, report).await,
        Err(error) if overtaken => {
            tracing::warn!(%error, "overtaken first scan failed");
            settle_idle(task).await;
            Ok(())
        }
        Err(error) => Err(error),
    };
    if let Err(error) = &installed {
        fail_refresh(task, error).await;
    }
    installed.is_ok()
}

/// [LIVE-CONFIG-STARTUP] Waits for an edit to the configuration that a failed
/// startup read, then announces the next attempt. Returns `false` when a
/// manual refresh has already recovered the session.
async fn restart_after_config_change(task: &RefreshTask) -> bool {
    let changed = task.session.lock().await.config_changed();
    changed.notified().await;
    let mut session = task.session.lock().await;
    let failed = session.restart_first_pass();
    let running = running_now(&session, None);
    drop(session);
    if failed {
        task.service.restart_first_report();
        publish_state(&task.client, &task.startup_state, running).await;
    }
    failed
}

/// Inputs required to run and commit the deferred cold pass.
pub(crate) struct RefreshTask {
    /// Cache-seeded session that will receive the fresh pipeline.
    pub(crate) session: Arc<Mutex<AnalysisSession>>,
    /// Live service used to retain the previous report snapshot.
    pub(crate) service: Arc<LiveService>,
    /// LSP client used for push notifications.
    pub(crate) client: Client,
    /// Workspace root.
    pub(crate) root: PathBuf,
    /// Minimum subtree size.
    pub(crate) min_nodes: u32,
    /// Whether the fingerprint cache is enabled.
    pub(crate) incremental: bool,
    /// Optional explicit `.deslop.toml` path.
    pub(crate) config_path: Option<PathBuf>,
    /// Provider used by the cold pass.
    pub(crate) provider: Arc<dyn EmbeddingProvider>,
    /// Embedding mode used by the cold pass.
    pub(crate) mode: EmbeddingMode,
    /// Broadcast sender shared with the scheduler so MCP IPC
    /// subscribers see the cache-seed cold-pass commit alongside
    /// scheduler-driven passes.
    pub(crate) report_changed: ReportChangedSender,
    /// Retained startup state, including the original error when refresh fails.
    pub(crate) startup_state: Arc<Mutex<AnalysisState>>,
}

/// Runs `PipelineSession::initialise` on a blocking thread so the
/// cache-seeded session can keep serving queries while the cold pass
/// catches up.
async fn initialise_in_background(
    task: &RefreshTask,
) -> Result<(PipelineSession, deslop_core::Report), LiveError> {
    let root = task.root.clone();
    let config_path = task.config_path.clone();
    let provider = Arc::clone(&task.provider);
    let mode = task.mode;
    let min_nodes = task.min_nodes;
    let incremental = task.incremental;
    tokio::task::spawn_blocking(move || {
        let embedding = EmbeddingSettings {
            mode,
            provider: Some(provider.as_ref()),
            batch_yield: live_batch_yield(mode),
            progress: None,
        };
        Ok(PipelineSession::initialise_for_edits(
            root,
            min_nodes,
            incremental,
            config_path,
            embedding,
        )?)
    })
    .await
    .map_err(|error| LiveError::SchedulerBusy {
        message: error.to_string(),
    })?
}

/// Installs the freshly-built pipeline on the session, computes the
/// delta, retains the previous snapshot, and pushes the report-changed
/// and state notifications. A scan that a manual refresh has overtaken only
/// settles the state: the installed report is newer ([LIVE-CACHE-SEED]).
async fn commit_refresh(
    task: &RefreshTask,
    pipeline: PipelineSession,
    report: deslop_core::Report,
) -> Result<(), LiveError> {
    let installed = {
        let mut guard = task.session.lock().await;
        if !guard.is_seed_only() {
            drop(guard);
            settle_idle(task).await;
            return Ok(());
        }
        let previous_generation = guard.generation();
        let previous_report = guard.report();
        guard.install_pipeline(pipeline, report).map(|_previous| {
            let generation = guard.generation();
            let current = guard.report();
            let delta = ReportDelta::between(
                Some((previous_generation, previous_report.as_ref())),
                generation,
                current.as_ref(),
            );
            // Persist the post-cold-pass snapshot so the next LSP
            // startup has a warm seed cache ([LIVE-SEED-CACHE]). The
            // call is the only seed-cache write path in this module.
            guard.persist_seed_cache();
            // [LIVE-OPEN-BUFFERS] The replayed seed-window versions now
            // ride on the installed report's `analysed_buffers`.
            let _replayed = guard.take_deferred_acknowledgements();
            (previous_generation, previous_report, generation, delta)
        })
    };
    let (previous_generation, previous_report, generation, delta) = installed?;
    task.service.finish_first_report(Ok(()));
    task.service
        .remember_snapshot(previous_generation, previous_report)
        .await;
    let notification = ReportChangedNotification {
        generation,
        summary: ChangeSummary::from_delta(&delta),
    };
    broadcast_report_changed(&task.report_changed, notification.clone());
    task.client
        .send_notification::<ReportChangedLspNotification>(notification)
        .await;
    // [LIVE-CACHE-SEED-READINESS] Installation and deferred replay are complete.
    settle_idle(task).await;
    Ok(())
}

/// Ends the startup pass: the session holds usable results.
async fn settle_idle(task: &RefreshTask) {
    publish_state(&task.client, &task.startup_state, AnalysisState::Idle).await;
}

/// Wakes first-report readers with the same error the editor sees, unless the
/// pass installed its report and only the changes queued behind it failed:
/// that report is usable, and the next change runs them again.
async fn fail_refresh(task: &RefreshTask, error: &LiveError) {
    let unusable = task.session.lock().await.is_seed_only();
    let outcome = if unusable {
        Err(error.to_string())
    } else {
        Ok(())
    };
    task.service.finish_first_report(outcome);
    report_refresh_error(&task.client, &task.startup_state, error).await;
}

/// Logs the refresh failure and pushes an `errored` analysis-state
/// notification so the editor surfaces the failure.
async fn report_refresh_error(
    client: &Client,
    startup_state: &Mutex<AnalysisState>,
    error: &LiveError,
) {
    tracing::error!(%error, "cache_seed_refresh_failed");
    publish_state(
        client,
        startup_state,
        AnalysisState::Errored {
            message: error.to_string(),
        },
    )
    .await;
}

/// Pushes the current [`AnalysisState`] to a freshly-connected editor
/// from `initialized()`. A late editor receives the current running, idle or
/// failed outcome even when it missed all earlier startup notifications.
pub(crate) async fn push_initial_state(client: &Client, startup_state: &Mutex<AnalysisState>) {
    let state = startup_state.lock().await;
    push_state(client, state.clone()).await;
    // Held through delivery, so a late state cannot overtake this one.
    drop(state);
}

/// Serializes retained state and notification delivery with late initialization.
pub(crate) async fn publish_state(
    client: &Client,
    startup_state: &Mutex<AnalysisState>,
    state: AnalysisState,
) {
    let mut current = startup_state.lock().await;
    *current = state.clone();
    push_state(client, state).await;
    // Held through delivery, serializing it with late initialization.
    drop(current);
}

/// Pushes a `deslop/analysisState` notification carrying the tagged
/// [`AnalysisState`] object (`running`, `idle`, `errored`).
async fn push_state(client: &Client, state: AnalysisState) {
    client
        .send_notification::<AnalysisStateLspNotification>(state)
        .await;
}

/// Milliseconds since the UNIX epoch via the production clock, reused so
/// the cold-pass `started_at_ms` matches the scheduler's timestamps.
pub(crate) fn now_ms() -> u64 {
    SystemClock::new().now_ms()
}

/// Returns the per-batch sleep yield for the embedding pipeline. `None`
/// when embeddings are off; `Some(LIVE_EMBEDDING_BATCH_SLEEP)` otherwise.
fn live_batch_yield(mode: EmbeddingMode) -> Option<Duration> {
    if matches!(mode, EmbeddingMode::Off) {
        None
    } else {
        Some(LIVE_EMBEDDING_BATCH_SLEEP)
    }
}

#[cfg(test)]
mod tests;

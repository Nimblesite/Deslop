//! Background embedding-refresh jobs: run off the async runtime, commit
//! the report when still current, and record the delta baseline
//! ([LIVE-DELTA-HISTORY]).

use std::{collections::BTreeMap, sync::Arc};

use tokio::sync::Mutex;

use super::remember;
use crate::{
    delta::DeltaBaseline,
    live::{
        embedding_refresh::{run_embedding_refresh, EmbeddingRefreshJob},
        session::AnalysisSession,
    },
    report::Report,
};

/// Runs one refresh job on a blocking worker and commits its report if
/// the job is still current.
pub(super) async fn run_background_refresh(
    inner: Arc<Mutex<AnalysisSession>>,
    previous_reports: Arc<Mutex<BTreeMap<u64, DeltaBaseline>>>,
    mut job: EmbeddingRefreshJob,
) {
    loop {
        let outcome = tokio::task::spawn_blocking(move || run_embedding_refresh(job)).await;
        match outcome {
            Ok(Ok((finished, report))) => {
                let next =
                    commit_background_refresh(&inner, &previous_reports, finished, report).await;
                let Some(retry) = next else { break };
                job = retry;
            }
            Ok(Err(failure)) => {
                report_background_error(Arc::clone(&inner), &failure).await;
                break;
            }
            Err(error) => {
                tracing::error!(%error, "embedding refresh task failed");
                break;
            }
        }
    }
}

/// Swaps a completed refresh report into the live session and records
/// the previous generation for delta queries.
async fn commit_background_refresh(
    inner: &Arc<Mutex<AnalysisSession>>,
    previous_reports: &Arc<Mutex<BTreeMap<u64, DeltaBaseline>>>,
    job: EmbeddingRefreshJob,
    report: Report,
) -> Option<EmbeddingRefreshJob> {
    let committed = {
        let mut guard = inner.lock().await;
        if guard.embedding_refresh_is_current(&job)
            && !guard.embedding_refresh_matches_sources(&job)
        {
            tracing::debug!("embedding refresh sources changed; retrying current selection");
            return Some(guard.prepare_embedding_refresh(Arc::clone(&job.provider)));
        }
        guard.commit_embedding_refresh(&job, report)
    };
    if let Some(committed) = committed {
        remember(
            previous_reports,
            committed.previous_generation,
            committed.previous_report.as_ref(),
        )
        .await;
        job.report_complete();
        tracing::info!(
            provider = %job.spec.provider_id,
            model = %job.spec.model_id,
            provenance = ?committed.provenance,
            "embedding refresh committed",
        );
    }
    None
}

/// Emits progress and logs for a failed background refresh, when that
/// refresh is still the one the user is waiting on.
///
/// The currency check mirrors the success path's
/// ([`AnalysisSession::commit_embedding_refresh`]): a job the user has
/// already superseded announces nothing. Without it a slow failing job
/// could land its terminal `failed` *after* a newer job announced
/// `complete`, and clients hold one embedding-progress signal rather
/// than one per revision, so the stale failure would be the verdict on
/// screen for a refresh that actually succeeded.
async fn report_background_error(
    inner: Arc<Mutex<AnalysisSession>>,
    failure: &crate::live::embedding_refresh::FailedEmbeddingRefresh,
) {
    let current = {
        let guard = inner.lock().await;
        guard.embedding_refresh_is_current(&failure.job)
    };
    if current {
        failure.job.report_failed(failure.message.clone());
    }
    tracing::warn!(
        error = %failure.message,
        superseded = !current,
        "embedding refresh failed",
    );
}

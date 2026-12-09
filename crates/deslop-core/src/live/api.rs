//! `LiveApi` trait and concrete [`LiveService`] implementation
//! ([LIVE-QUERY-API]).
//!
//! Exposes the nine query methods documented in `docs/specs/live.md`
//! over an async surface so the LSP / MCP transports can `await`
//! them.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use async_trait::async_trait;
use tokio::sync::{watch, Mutex};

mod readiness;

use super::{
    embedding_refresh::{run_embedding_refresh, EmbeddingRefreshJob},
    errors::LiveError,
    session::AnalysisSession,
    wire::{EmbeddingModelInfo, FileReport, FindSimilarRequest, FindSimilarResult, SessionConfig},
};
use crate::{
    delta::{DeltaBaseline, ReportDelta},
    embedding::{EmbeddingProvider, ProviderRegistry, RegistryError},
    report::{EmbeddingProvenance, PairComparison, PairComparisonParams, Report, ReportCluster},
    wire_generated::AnalysedBuffer,
};

/// Pseudo-provider accepted by `deslop/embeddingSetModel` to disable embeddings.
const OFF_PROVIDER_ID: &str = "off";

/// [LIVE-DELTA-HISTORY] Past generations whose report `report/delta`
/// can still diff against. Older generations are released and answered
/// with a restatement, so a long-running session holds a fixed number of
/// reports rather than one per edit.
pub const DELTA_HISTORY_GENERATIONS: usize = 8;

/// Stable async surface every transport (LSP, MCP) forwards to.
#[async_trait]
pub trait LiveApi: Send + Sync + std::fmt::Debug {
    /// `report/get` — full current snapshot.
    async fn report_get(&self) -> Arc<Report>;

    /// `report/delta` — pull changes since `since`. `None` means the
    /// caller is not behind the head.
    async fn report_delta(&self, since: u64) -> Option<ReportDelta>;

    /// `report/forFile` — clusters whose occurrences touch `path`.
    async fn report_for_file(&self, path: &Path) -> FileReport;

    /// `report/forRange` — clusters overlapping the byte range.
    async fn report_for_range(
        &self,
        path: &Path,
        start_byte: usize,
        end_byte: usize,
    ) -> Vec<ReportCluster>;

    /// `cluster/byId` — fetch cluster by stable id.
    ///
    /// # Errors
    ///
    /// Returns [`LiveError::UnknownCluster`] when no cluster matches.
    async fn cluster_by_id(&self, id: &str) -> Result<ReportCluster, LiveError>;

    /// `pair/compare` — evidence for exactly two caller-selected endpoints.
    ///
    /// # Errors
    ///
    /// Returns [`LiveError`] when an endpoint is absent from the current
    /// generation or active embedding evidence cannot be measured.
    async fn pair_compare(
        &self,
        params: &PairComparisonParams,
    ) -> Result<PairComparison, LiveError>;

    /// `merge/plan` — the mechanical call-site merge for a cluster
    /// ([AUTOFIX-MERGE-MCP]). Read-only; refusals arrive as
    /// `ai_or_human` verdicts, never as errors.
    ///
    /// # Errors
    ///
    /// Returns [`LiveError::UnknownCluster`] when no cluster matches
    /// and [`LiveError::Core`] when the occurrence file fails to parse.
    async fn merge_plan(
        &self,
        cluster_id: &str,
    ) -> Result<crate::wire_generated::MergePlan, LiveError>;

    /// `duplicates/findSimilar` — agent-facing similarity probe.
    ///
    /// # Errors
    ///
    /// Returns [`LiveError`] for parse failures, unsupported
    /// languages, and out-of-workspace paths.
    async fn find_similar(
        &self,
        request: &FindSimilarRequest,
    ) -> Result<FindSimilarResult, LiveError>;

    /// `embedding/listModels` — enumerate available models.
    async fn embedding_list_models(&self) -> Vec<EmbeddingModelInfo>;

    /// `embedding/setModel` — swap providers atomically.
    ///
    /// # Errors
    ///
    /// Returns [`LiveError::ProviderUnreachable`] when the requested
    /// provider cannot be constructed, and other [`LiveError`]
    /// variants when the post-swap pipeline pass fails.
    async fn embedding_set_model(
        &self,
        provider_id: &str,
        model_id: &str,
        endpoint: Option<&str>,
    ) -> Result<Option<EmbeddingProvenance>, LiveError>;

    /// `session/config` — resolved configuration snapshot.
    async fn session_config(&self) -> SessionConfig;

    /// Returns every cluster mass in report order.
    async fn all_cluster_masses(&self) -> Vec<u64>;
}

/// Concrete [`LiveApi`] implementation backed by an [`AnalysisSession`].
#[derive(Debug)]
pub struct LiveService {
    /// Shared session lock.
    inner: Arc<Mutex<AnalysisSession>>,
    /// [LIVE-COLD-START] None until a first result exists; retains startup failures.
    first_report: watch::Sender<Option<Result<(), String>>>,
    /// The last [`DELTA_HISTORY_GENERATIONS`] filed report baselines, keyed
    /// by generation, that `report/delta` diffs against ([LIVE-DELTA-HISTORY]).
    /// Each entry stores only sorted id-to-digest tables, releasing the full
    /// [`Report`] immediately.
    previous_reports: Arc<Mutex<BTreeMap<u64, DeltaBaseline>>>,
    /// Endpoint passed to `embedding/listModels` lookups. Defaults to
    /// the Ollama default.
    ollama_endpoint: String,
}

impl LiveService {
    /// Constructs a new service wrapping `session`.
    #[must_use]
    pub fn new(session: Arc<Mutex<AnalysisSession>>) -> Self {
        Self::with_first_report(session, true)
    }

    /// Overrides the Ollama endpoint used by `embedding/listModels`.
    pub fn set_ollama_endpoint(&mut self, endpoint: String) {
        self.ollama_endpoint = endpoint;
    }

    /// Returns the shared session lock so transports can drive
    /// scheduler-style passes (e.g. on `textDocument/didChange`)
    /// without the service having to know about every transport
    /// affordance.
    #[must_use]
    pub fn session(&self) -> Arc<Mutex<AnalysisSession>> {
        Arc::clone(&self.inner)
    }

    /// Locks the session, refreshes it when its inputs are stale, and
    /// answers `query` from it: every read the API serves goes through
    /// here so no surface can read a stale generation.
    async fn refreshed<T>(&self, query: impl FnOnce(&mut AnalysisSession) -> T) -> T {
        let mut guard = self.inner.lock().await;
        guard.refresh_if_stale();
        let answer = query(&mut guard);
        drop(guard);
        answer
    }

    /// [LIVE-OPEN-BUFFERS] The current report together with the editor
    /// version of each open buffer it analysed, read under one lock so the
    /// versions describe exactly this report.
    pub async fn report_with_buffers(&self) -> (Arc<Report>, Vec<AnalysedBuffer>) {
        self.refreshed(|session| (session.report(), session.analysed_versions()))
            .await
    }

    /// Files a compact baseline of `report` as generation `generation` for
    /// `report/delta` and releases any entry older than the window
    /// ([LIVE-DELTA-HISTORY]).
    pub async fn remember_snapshot(&self, generation: u64, report: Arc<Report>) {
        remember(&self.previous_reports, generation, report.as_ref()).await;
    }

    /// Queues an already-constructed provider for low-priority
    /// embedding refresh work. Returns immediately with `None`; the
    /// new provenance becomes visible through `report_get` after the
    /// background pass commits.
    ///
    /// # Errors
    ///
    /// This path is infallible after provider construction. It stays
    /// fallible to mirror [`LiveApi::embedding_set_model`].
    pub async fn embedding_set_provider(
        &self,
        provider: Arc<dyn EmbeddingProvider>,
    ) -> Result<Option<EmbeddingProvenance>, LiveError> {
        let job = {
            let mut guard = self.inner.lock().await;
            guard.prepare_embedding_refresh(provider)
        };
        self.spawn_embedding_refresh(job);
        Ok(None)
    }

    /// Starts detached low-priority embedding refresh work.
    fn spawn_embedding_refresh(&self, job: EmbeddingRefreshJob) {
        let inner = Arc::clone(&self.inner);
        let previous_reports = Arc::clone(&self.previous_reports);
        let _join = tokio::spawn(async move {
            run_background_refresh(inner, previous_reports, job).await;
        });
    }
}

#[async_trait]
impl LiveApi for LiveService {
    async fn report_get(&self) -> Arc<Report> {
        let mut guard = self.inner.lock().await;
        guard.refresh_if_stale();
        guard.report()
    }

    async fn report_delta(&self, since: u64) -> Option<ReportDelta> {
        let (current_gen, current_report, analysed) = {
            let mut guard = self.inner.lock().await;
            guard.refresh_if_stale();
            (
                guard.generation(),
                guard.report(),
                guard.analysed_versions(),
            )
        };
        if since == current_gen {
            return None;
        }
        let prev = self.previous_reports.lock().await.get(&since).cloned();
        let mut delta = ReportDelta::between_baseline(
            prev.as_ref().map(|baseline| (since, baseline)),
            current_gen,
            current_report.as_ref(),
        );
        delta.analysed_buffers = Some(analysed);
        Some(delta)
    }

    async fn report_for_file(&self, path: &Path) -> FileReport {
        self.refreshed(|session| session.report_for_file(path))
            .await
    }

    async fn report_for_range(
        &self,
        path: &Path,
        start_byte: usize,
        end_byte: usize,
    ) -> Vec<ReportCluster> {
        self.refreshed(|session| session.report_for_range(path, start_byte, end_byte))
            .await
    }

    async fn cluster_by_id(&self, id: &str) -> Result<ReportCluster, LiveError> {
        self.refreshed(|session| session.cluster_by_id(id)).await
    }

    async fn pair_compare(
        &self,
        params: &PairComparisonParams,
    ) -> Result<PairComparison, LiveError> {
        self.refreshed(|session| session.compare_pair(params)).await
    }

    async fn merge_plan(
        &self,
        cluster_id: &str,
    ) -> Result<crate::wire_generated::MergePlan, LiveError> {
        self.refreshed(|session| crate::live::merge::merge_plan_for(session, cluster_id))
            .await
    }

    async fn find_similar(
        &self,
        request: &FindSimilarRequest,
    ) -> Result<FindSimilarResult, LiveError> {
        self.refreshed(|session| session.find_similar(request))
            .await
    }

    async fn embedding_list_models(&self) -> Vec<EmbeddingModelInfo> {
        AnalysisSession::list_embedding_models(&self.ollama_endpoint)
    }

    async fn embedding_set_model(
        &self,
        provider_id: &str,
        model_id: &str,
        endpoint: Option<&str>,
    ) -> Result<Option<EmbeddingProvenance>, LiveError> {
        if provider_id == OFF_PROVIDER_ID {
            return disable_embeddings(self).await;
        }
        let provider = build_provider(provider_id, model_id, endpoint)?;
        self.embedding_set_provider(provider).await
    }

    async fn session_config(&self) -> SessionConfig {
        let guard = self.inner.lock().await;
        guard.session_config()
    }

    async fn all_cluster_masses(&self) -> Vec<u64> {
        let guard = self.inner.lock().await;
        guard
            .report()
            .clusters
            .iter()
            .map(|cluster| cluster.mass)
            .collect()
    }
}

/// Disables the live session embedding pass and records delta history.
///
/// # Errors
///
/// Returns [`LiveError`] when the no-embedding refresh fails.
async fn disable_embeddings(
    service: &LiveService,
) -> Result<Option<EmbeddingProvenance>, LiveError> {
    let (previous_generation, previous_report, to_generation) = {
        let mut guard = service.inner.lock().await;
        let previous_generation = guard.generation();
        let previous_report = guard.report();
        let delta = guard.disable_embeddings()?;
        drop(guard);
        (previous_generation, previous_report, delta.to_generation)
    };
    service
        .remember_snapshot(previous_generation, previous_report)
        .await;
    tracing::info!(generation = to_generation, "embedding analysis disabled");
    Ok(None)
}

/// Files a compact [`DeltaBaseline`] of `report` under `generation` and
/// releases every generation older than the newest
/// [`DELTA_HISTORY_GENERATIONS`] ([LIVE-DELTA-HISTORY]).
async fn remember(
    previous_reports: &Mutex<BTreeMap<u64, DeltaBaseline>>,
    generation: u64,
    report: &Report,
) {
    if generation == 0 {
        return; // No report has ever been published at generation zero.
    }
    let Some(baseline) = DeltaBaseline::from_report(report) else {
        tracing::warn!(
            generation,
            "delta baseline digest failed; omitting history entry"
        );
        return;
    };
    let mut history = previous_reports.lock().await;
    let _previous = history.insert(generation, baseline);
    while history.len() > DELTA_HISTORY_GENERATIONS {
        let _released = history.pop_first();
    }
    drop(history);
}

/// Runs one refresh job on a blocking worker and commits its report if
/// the job is still current.
async fn run_background_refresh(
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
    failure: &super::embedding_refresh::FailedEmbeddingRefresh,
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

/// Constructs an [`EmbeddingProvider`] from a `(provider_id, model_id,
/// endpoint?)` tuple via the production [`ProviderRegistry`].
fn build_provider(
    provider_id: &str,
    model_id: &str,
    endpoint: Option<&str>,
) -> Result<Arc<dyn EmbeddingProvider>, LiveError> {
    let registry = ProviderRegistry::production();
    registry
        .build(provider_id, model_id, endpoint)
        .map_err(|err| registry_error_to_live(err, endpoint))
}

/// Lifts a [`RegistryError`] into the live module's error type.
fn registry_error_to_live(error: RegistryError, endpoint: Option<&str>) -> LiveError {
    match error {
        RegistryError::Unsupported {
            requested,
            registered,
        } => LiveError::UnsupportedProvider {
            requested,
            registered,
        },
        RegistryError::Provider(provider_error) => LiveError::ProviderUnreachable {
            endpoint: endpoint
                .unwrap_or(crate::embedding::DEFAULT_OLLAMA_ENDPOINT)
                .to_owned(),
            message: provider_error.to_string(),
        },
    }
}

/// Convenience constructor that wraps `session` in a [`LiveService`].
/// Free function (not a method) so the call site reads
/// `service_from_session(session)` whether or not the caller already
/// holds a service builder type.
#[must_use]
pub fn service_from_session(session: Arc<Mutex<AnalysisSession>>) -> LiveService {
    LiveService::new(session)
}

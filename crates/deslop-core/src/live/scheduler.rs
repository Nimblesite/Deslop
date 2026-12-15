//! Single-flight coalescing re-analysis scheduler ([LIVE-SCHEDULER]).
//!
//! Owns one `tokio` task that consumes file-change events from the
//! watcher, feeds them into a [`Debouncer`], and dispatches an
//! [`AnalysisSession::apply_changes`] pass when the debouncer reports
//! ready. Only one pass runs at a time — incoming events queue while
//! the previous pass finishes.

use std::{path::PathBuf, sync::Arc, time::Duration};

use tokio::{
    sync::{
        broadcast::{self, Sender as BroadcastSender},
        mpsc::UnboundedReceiver,
        Mutex,
    },
    time,
};

use super::{
    clock::{Clock, SystemClock},
    debouncer::Debouncer,
    notifications::{broadcast_report_changed, broadcast_state, run_beside_readers},
    session::AnalysisSession,
    wire::{AnalysisState, ChangeSummary, ReportChangedNotification},
};

/// Channel capacity for the broadcast channels. Larger capacities
/// trade memory for tolerance to slow subscribers ([LIVE-PERF-BUDGETS]).
const BROADCAST_CAPACITY: usize = 64;

/// Debounce checks run only while file changes are pending.
const PENDING_TICK_INTERVAL: Duration = Duration::from_millis(50);

/// [LIVE-SCHEDULER-REST] How many times its own cost a pass rests before
/// the next one may start.
pub const REST_FACTOR: u64 = 3;

/// [LIVE-SCHEDULER-REST] The longest rest one pass can earn.
pub const REST_CAP_MS: u64 = 300_000;

/// Distinguishes queued seed changes from a completed analysis pass.
enum PassOutcome {
    /// [LIVE-CACHE-SEED-READINESS] The cold pipeline still owns unfinished work.
    Deferred,
    /// A ready pipeline completed, with a notification only for new generations.
    Completed(Option<ReportChangedNotification>),
}

/// Background scheduler handle.
#[derive(Debug)]
pub struct Scheduler {
    /// Broadcaster for `report/changed`.
    report_changed: BroadcastSender<ReportChangedNotification>,
    /// Broadcaster for `analysis/state`.
    analysis_state: BroadcastSender<AnalysisState>,
}

impl Scheduler {
    /// Spawns the scheduler task. The returned [`Scheduler`] handle
    /// outlives the task and exposes subscription endpoints.
    #[must_use]
    pub fn start(
        session: Arc<Mutex<AnalysisSession>>,
        watcher_rx: UnboundedReceiver<PathBuf>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let (report_changed, _) =
            broadcast::channel::<ReportChangedNotification>(BROADCAST_CAPACITY);
        let (analysis_state, _) = broadcast::channel::<AnalysisState>(BROADCAST_CAPACITY);
        let task_state = SchedulerTaskState::new(
            session,
            watcher_rx,
            clock,
            report_changed.clone(),
            analysis_state.clone(),
        );
        let _join = tokio::spawn(task_state.run());
        Self {
            report_changed,
            analysis_state,
        }
    }

    /// Subscribes to `report/changed` notifications.
    #[must_use]
    pub fn subscribe_report_changed(
        &self,
    ) -> tokio::sync::broadcast::Receiver<ReportChangedNotification> {
        self.report_changed.subscribe()
    }

    /// Returns the underlying `report/changed` broadcast sender so
    /// out-of-band paths (cache-seed cold pass, IPC subscribers) can
    /// route through the same fan-out as the scheduler's own passes.
    /// Cloning a `Sender` is cheap; consumers call `.subscribe()` on
    /// the clone to attach.
    #[must_use]
    pub fn report_changed_sender(
        &self,
    ) -> tokio::sync::broadcast::Sender<ReportChangedNotification> {
        self.report_changed.clone()
    }

    /// Subscribes to `analysis/state` notifications.
    #[must_use]
    pub fn subscribe_state(&self) -> tokio::sync::broadcast::Receiver<AnalysisState> {
        self.analysis_state.subscribe()
    }

    /// Returns the `analysis/state` broadcast sender, so a pass run outside
    /// the scheduler — an editor's buffer edit, a manual refresh — announces
    /// itself on the same ordered stream as the scheduler's own
    /// ([LIVE-PASS-KIND]).
    #[must_use]
    pub fn state_sender(&self) -> tokio::sync::broadcast::Sender<AnalysisState> {
        self.analysis_state.clone()
    }

    /// Convenience constructor for the default [`SystemClock`].
    #[must_use]
    pub fn with_system_clock(
        session: Arc<Mutex<AnalysisSession>>,
        watcher_rx: UnboundedReceiver<PathBuf>,
    ) -> Self {
        Self::start(session, watcher_rx, Arc::new(SystemClock::new()))
    }
}

/// Encapsulates the long-running task state. Lives on its own
/// `tokio` task spawned by [`Scheduler::start`].
#[derive(Debug)]
struct SchedulerTaskState {
    /// Shared session lock.
    session: Arc<Mutex<AnalysisSession>>,
    /// Watcher channel.
    watcher_rx: UnboundedReceiver<PathBuf>,
    /// Debouncer instance, keyed off `clock`.
    debouncer: Debouncer,
    /// `report/changed` broadcaster.
    report_changed: BroadcastSender<ReportChangedNotification>,
    /// Observes out-of-band `report/changed` broadcasts (such as cold-pass
    /// install or manual refresh) so the next no-op pass does not re-announce
    /// a generation subscribers already received ([LIVE-SCHEDULER-NOOP]).
    announced: broadcast::Receiver<ReportChangedNotification>,
    /// `analysis/state` broadcaster.
    analysis_state: BroadcastSender<AnalysisState>,
    /// Shared clock used for tick timestamps.
    clock: Arc<dyn Clock>,
    /// Generation carried by the last `report/changed` this scheduler
    /// sent. `None` until the first one goes out. Reads through
    /// [`LiveApi`](crate::live::LiveApi) refresh the session
    /// out-of-band and can advance the generation without announcing
    /// it, so "did this pass change anything" is the wrong question —
    /// the right one is "do subscribers already know about this
    /// generation" ([LIVE-SCHEDULER-NOOP]).
    last_announced_generation: Option<u64>,
    /// [LIVE-SCHEDULER-REST] The clock time before which no pass starts.
    rested_at_ms: u64,
}

impl SchedulerTaskState {
    /// Constructs a fresh task state.
    fn new(
        session: Arc<Mutex<AnalysisSession>>,
        watcher_rx: UnboundedReceiver<PathBuf>,
        clock: Arc<dyn Clock>,
        report_changed: BroadcastSender<ReportChangedNotification>,
        analysis_state: BroadcastSender<AnalysisState>,
    ) -> Self {
        let debouncer = Debouncer::new(Arc::clone(&clock));
        let announced = report_changed.subscribe();
        Self {
            session,
            watcher_rx,
            debouncer,
            report_changed,
            announced,
            analysis_state,
            clock,
            last_announced_generation: None,
            rested_at_ms: 0,
        }
    }

    /// Top-level event loop. `initialize` / `reportGet` already supplied
    /// the baseline generation, so it must not be re-announced
    /// ([LIVE-SCHEDULER-NOOP]).
    async fn run(mut self) {
        self.last_announced_generation = Some(self.session.lock().await.generation());
        let mut tick = time::interval(PENDING_TICK_INTERVAL);
        tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                maybe_path = self.watcher_rx.recv() => {
                    let Some(path) = maybe_path else { break };
                    self.debouncer.push(path);
                }
                // [LIVE-SCHEDULER-IDLE] With no pending changes, only a
                // watcher event can wake us. Missed idle ticks never replay.
                _ = tick.tick(), if self.debouncer.has_pending() => {
                    self.maybe_dispatch().await;
                }
            }
        }
        self.dispatch_pending().await;
    }

    /// Drains the debouncer and runs a re-analysis pass when due.
    ///
    /// [LIVE-SCHEDULER-REST] Changes that arrive while the last pass is
    /// still resting stay queued and run together when the rest ends.
    async fn maybe_dispatch(&mut self) {
        let resting = self.clock.now_ms() < self.rested_at_ms;
        if resting || !self.debouncer.has_pending() || !self.debouncer.ready_to_flush() {
            return;
        }
        self.dispatch_pending().await;
    }

    /// [LIVE-WATCHER-DELIVERY] Finishes accepted work before a closed input stops us.
    async fn dispatch_pending(&mut self) {
        if !self.debouncer.has_pending() {
            return;
        }
        let changed = self.debouncer.flush();
        let started_at = self.clock.now_ms();
        self.run_pass(&changed, started_at).await;
        self.rest_after(started_at, changed.len());
    }

    /// [LIVE-SCHEDULER-REST] Books the rest the pass that just ended earned.
    fn rest_after(&mut self, started_at: u64, paths: usize) {
        let ended_at = self.clock.now_ms();
        let cost_ms = ended_at.saturating_sub(started_at);
        let rest_ms = cost_ms.saturating_mul(REST_FACTOR).min(REST_CAP_MS);
        self.rested_at_ms = ended_at.saturating_add(rest_ms);
        tracing::info!(paths, cost_ms, rest_ms, "live pass complete");
    }

    /// Completes the observable lifecycle of the dispatched pass.
    fn broadcast_outcome(&self, outcome: Result<PassOutcome, String>) {
        match outcome {
            Ok(PassOutcome::Deferred) => {}
            Ok(PassOutcome::Completed(notification)) => {
                if let Some(notification) = notification {
                    broadcast_report_changed(&self.report_changed, notification);
                }
                broadcast_state(&self.analysis_state, AnalysisState::Idle);
            }
            Err(message) => {
                tracing::warn!(error = %message, "live pass failed");
                broadcast_state(&self.analysis_state, AnalysisState::Errored { message });
            }
        }
    }

    /// Runs a single `apply_changes` pass and announces it from start to
    /// finish.
    ///
    /// [LIVE-PASS-KIND] Both ends are announced under the session lock. The
    /// kind is therefore the one this pass runs as — a full scan while the
    /// session has served nothing, an update of `changed` files after that —
    /// and no other pass's `running` can overtake this pass's `idle`.
    async fn run_pass(&mut self, changed: &[PathBuf], started_at_ms: u64) {
        let session = Arc::clone(&self.session);
        let mut guard = session.lock().await;
        // [LIVE-PASS-KIND] A seed-only session folds these changes into
        // the startup pass, which is already announced and settles the
        // state itself; a `running` here would have no `idle` to end it.
        if !guard.is_seed_only() {
            broadcast_state(
                &self.analysis_state,
                guard.running_state(started_at_ms, Some(changed.len())),
            );
        }
        let outcome = run_beside_readers(|| self.pass_outcome(&mut guard, changed));
        self.broadcast_outcome(outcome);
        drop(guard);
    }

    /// Applies `changed` and translates the result into a wire
    /// notification.
    ///
    /// Completes without a notification when subscribers already hold this generation
    /// ([LIVE-SCHEDULER-NOOP]) — announcing it only makes the panel,
    /// the diagnostics publisher and the MCP round-trip `reportDelta`
    /// → `reportGet` to re-fetch identical bytes. One production LSP
    /// served 281 such `reportGet` calls in two hours of build churn
    /// .
    ///
    /// The baseline is the last generation *announced*, never the one
    /// this pass happened to start from, so a generation an
    /// out-of-band read published silently still reaches subscribers
    /// here rather than being mistaken for a no-op.
    fn pass_outcome(
        &mut self,
        session: &mut AnalysisSession,
        changed: &[PathBuf],
    ) -> Result<PassOutcome, String> {
        let delta = session
            .apply_changes(changed)
            .map_err(|err| err.to_string())?;
        if session.is_seed_only() {
            return Ok(PassOutcome::Deferred);
        }
        Ok(self.completed_pass(session.generation(), &delta, changed.len()))
    }

    /// Advances `last_announced_generation` past any out-of-band broadcast.
    fn sync_announced_generation(&mut self) {
        loop {
            match self.announced.try_recv() {
                Ok(note) => {
                    let latest = self
                        .last_announced_generation
                        .map_or(note.generation, |prev| prev.max(note.generation));
                    self.last_announced_generation = Some(latest);
                }
                Err(broadcast::error::TryRecvError::Lagged(_)) => {}
                Err(
                    broadcast::error::TryRecvError::Empty | broadcast::error::TryRecvError::Closed,
                ) => break,
            }
        }
    }

    /// Announces a completed generation only when subscribers have not seen it.
    fn completed_pass(
        &mut self,
        generation: u64,
        delta: &crate::ReportDelta,
        paths: usize,
    ) -> PassOutcome {
        self.sync_announced_generation();
        if self.last_announced_generation == Some(generation) {
            tracing::debug!(generation, paths, "no-op pass; nothing broadcast");
            return PassOutcome::Completed(None);
        }
        self.last_announced_generation = Some(generation);
        PassOutcome::Completed(Some(ReportChangedNotification {
            generation,
            summary: ChangeSummary::from_delta(delta),
        }))
    }
}

#[cfg(test)]
mod tests;

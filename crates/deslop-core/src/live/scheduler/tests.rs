//! [LIVE-SCHEDULER-IDLE] A quiet scheduler must not wake on a polling timer.

use std::{
    future::Future,
    pin::Pin,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
    task::{Context, Poll, Wake, Waker},
};

use anyhow::{Context as _, Result};
use tokio::sync::{broadcast::error::TryRecvError, mpsc};

use super::*;
use crate::{
    embedding::{EmbeddingMode, NoopProvider},
    live::{AnalysisPass, CAP_MS, QUIET_MS},
};

const CHANNEL_SIZE: usize = 4;
const MIN_NODES: u32 = 30;
const NO_WAKEUPS: usize = 0;
const SINGLE_WAKEUP: usize = 1;
const IDLE_WINDOW: Duration = Duration::from_secs(60);
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(CAP_MS);
const UNTRACKED_PATH: &str = "untracked.rs";

/// Counts wakeups without polling the scheduler while virtual time advances.
#[derive(Debug, Default)]
struct WakeCounter(AtomicUsize);

impl Wake for WakeCounter {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        let _previous = self.0.fetch_add(SINGLE_WAKEUP, Ordering::SeqCst);
    }
}

/// Makes the debouncer read the same virtual time as Tokio's timers.
#[derive(Debug)]
struct VirtualClock(time::Instant);

impl Clock for VirtualClock {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// Creates an empty analysis session so the test isolates scheduler work.
fn session(root: &std::path::Path) -> Result<Arc<Mutex<AnalysisSession>>> {
    Ok(Arc::new(Mutex::new(AnalysisSession::new(
        root.to_path_buf(),
        MIN_NODES,
        false,
        None,
        Arc::new(NoopProvider::new()),
    )?)))
}

/// Polls one turn, requiring `expected` for `why`, while keeping the task
/// available for subsequent events.
fn assert_polls(
    future: Pin<&mut impl Future<Output = ()>>,
    context: &mut Context<'_>,
    expected: Poll<()>,
    why: &str,
) {
    assert_eq!(future.poll(context), expected, "{why}");
}

/// Polls one turn while keeping the task available for subsequent events.
fn assert_pending(future: Pin<&mut impl Future<Output = ()>>, context: &mut Context<'_>) {
    assert_polls(future, context, Poll::Pending, "scheduler stays available");
}

/// Advances virtual time while the scheduler is parked on its input channel.
async fn assert_dormant(
    future: Pin<&mut impl Future<Output = ()>>,
    context: &mut Context<'_>,
    wakes: &WakeCounter,
) {
    assert_pending(future, context);
    wakes.0.store(NO_WAKEUPS, Ordering::SeqCst);
    time::advance(IDLE_WINDOW).await;
    assert_eq!(
        wakes.0.load(Ordering::SeqCst),
        NO_WAKEUPS,
        "a scheduler with no pending file changes must not wake on a timer"
    );
}

/// Owns watcher inputs and subscribed outputs for one scheduler task.
struct SchedulerInputs {
    /// Workspace retained until the scheduler finishes.
    root: tempfile::TempDir,
    /// An open channel keeps the quiet scheduler alive.
    events: mpsc::UnboundedSender<PathBuf>,
    /// Report publications must remain absent for an untracked path.
    reports: broadcast::Receiver<ReportChangedNotification>,
    /// Analysis lifecycle proves queued events still dispatch.
    states: broadcast::Receiver<AnalysisState>,
}

/// Builds the real scheduler future without spawning it, exposing its waker.
fn scheduler_fixture(root: tempfile::TempDir) -> Result<(SchedulerTaskState, SchedulerInputs)> {
    scheduler_fixture_on(root, Arc::new(VirtualClock(time::Instant::now())))
}

/// The same fixture reading time from the clock the test controls.
fn scheduler_fixture_on(
    root: tempfile::TempDir,
    clock: Arc<dyn Clock>,
) -> Result<(SchedulerTaskState, SchedulerInputs)> {
    let (events, receiver) = mpsc::unbounded_channel();
    let (report_sender, reports) = broadcast::channel(CHANNEL_SIZE);
    let (state_sender, states) = broadcast::channel(CHANNEL_SIZE);
    let task = SchedulerTaskState::new(
        session(root.path())?,
        receiver,
        clock,
        report_sender,
        state_sender,
    );
    let inputs = SchedulerInputs {
        root,
        events,
        reports,
        states,
    };
    Ok((task, inputs))
}

impl SchedulerInputs {
    /// Drives a queued event through the deadline and into a completed pass.
    async fn dispatch(
        &mut self,
        mut future: Pin<&mut impl Future<Output = ()>>,
        context: &mut Context<'_>,
        wakes: &WakeCounter,
    ) -> Result<()> {
        self.events.send(self.root.path().join(UNTRACKED_PATH))?;
        assert_eq!(wakes.0.load(Ordering::SeqCst), SINGLE_WAKEUP);
        assert_pending(future.as_mut(), context);
        time::advance(DEBOUNCE_WINDOW).await;
        assert_pending(future, context);
        assert_completed_pass(&mut self.states, &mut self.reports)
    }
}

/// Every pass these tests drive changes exactly one path.
const ONE_CHANGED_FILE: u64 = 1;

/// Pins both state transitions and the absence of a changed report.
fn assert_completed_pass(
    states: &mut broadcast::Receiver<AnalysisState>,
    reports: &mut broadcast::Receiver<ReportChangedNotification>,
) -> Result<()> {
    let running = states.try_recv()?;
    assert!(
        matches!(
            running,
            AnalysisState::Running {
                pass: AnalysisPass::Update,
                changed_files: Some(ONE_CHANGED_FILE),
                ..
            }
        ),
        "[LIVE-PASS-KIND] a watcher pass over a built session is a one-file update: {running:?}"
    );
    assert!(matches!(states.try_recv()?, AnalysisState::Idle));
    assert!(matches!(reports.try_recv(), Err(TryRecvError::Empty)));
    Ok(())
}

/// An event followed by channel closure must end the task without a timer.
fn assert_stopped(future: Pin<&mut impl Future<Output = ()>>, context: &mut Context<'_>) {
    assert_polls(
        future,
        context,
        Poll::Ready(()),
        "closed watcher stops the scheduler",
    );
}

#[tokio::test(start_paused = true)]
async fn empty_scheduler_sleeps_before_and_after_a_pass() -> Result<()> {
    let (task, mut inputs) = scheduler_fixture(tempfile::tempdir()?)?;
    let wakes = Arc::new(WakeCounter::default());
    let task_waker = Waker::from(Arc::clone(&wakes));
    let mut context = Context::from_waker(&task_waker);
    let mut future = Box::pin(task.run());
    assert_dormant(future.as_mut(), &mut context, &wakes).await;
    inputs
        .dispatch(future.as_mut(), &mut context, &wakes)
        .await?;
    assert_dormant(future.as_mut(), &mut context, &wakes).await;
    drop(inputs);
    assert_stopped(future.as_mut(), &mut context);
    Ok(())
}

/// [LIVE-WATCHER-DELIVERY] Already accepted changes finish when inputs close.
#[tokio::test(start_paused = true)]
async fn closed_watcher_flushes_queued_changes_before_scheduler_stops() -> Result<()> {
    let (task, inputs) = scheduler_fixture(tempfile::tempdir()?)?;
    inputs
        .events
        .send(inputs.root.path().join(UNTRACKED_PATH))?;
    let SchedulerInputs {
        root: _root,
        events,
        mut states,
        mut reports,
    } = inputs;
    let _report_sender = task.report_changed.clone();
    drop(events);
    let stopped_at = time::Instant::now();
    task.run().await;
    assert_eq!(stopped_at.elapsed(), Duration::ZERO);
    assert_completed_pass(&mut states, &mut reports)
}

/// Reopens the fixture's persisted report before its real pipeline is installed.
async fn use_cached_seed(task: &mut SchedulerTaskState, root: &std::path::Path) -> Result<()> {
    let seeded = AnalysisSession::try_seeded_from_cache(
        root.to_path_buf(),
        MIN_NODES,
        false,
        None,
        Arc::new(NoopProvider::new()),
        EmbeddingMode::Off,
    )
    .context("fixture must persist a usable report seed")?;
    assert!(seeded.is_seed_only());
    task.last_announced_generation = Some(seeded.generation());
    *task.session.lock().await = seeded;
    Ok(())
}

/// [LIVE-PASS-KIND] Queued seed changes ride the startup pass, which is
/// already announced: the scheduler says nothing, so neither a second
/// `running` with no `idle` to end it nor a premature `idle` goes out.
fn assert_deferred_pass(inputs: &mut SchedulerInputs) -> Result<()> {
    assert!(
        matches!(inputs.states.try_recv(), Err(TryRecvError::Empty)),
        "queued seed-only work must not announce a pass of its own"
    );
    assert!(
        matches!(inputs.states.try_recv(), Err(TryRecvError::Empty)),
        "queued seed-only work must not publish Idle before the pipeline exists"
    );
    assert!(matches!(
        inputs.reports.try_recv(),
        Err(TryRecvError::Empty)
    ));
    Ok(())
}

/// [LIVE-CACHE-SEED-READINESS] Queuing work cannot finish an outstanding cold scan.
#[tokio::test]
async fn seed_only_scheduler_stays_running_after_queuing_changes() -> Result<()> {
    let (mut task, mut inputs) = scheduler_fixture(tempfile::tempdir()?)?;
    use_cached_seed(&mut task, inputs.root.path()).await?;
    task.debouncer.push(inputs.root.path().join(UNTRACKED_PATH));
    task.dispatch_pending().await;
    assert_deferred_pass(&mut inputs)?;
    assert!(task.session.lock().await.is_seed_only());
    Ok(())
}

/// What one pass costs on the stepping clock, in milliseconds.
const PASS_COST_MS: u64 = 1_000;
const ONE_MS: u64 = 1;
const FROZEN: u64 = 0;

/// A clock the test sets by hand that can also move by a fixed step on
/// every read, so a pass takes a known time without any real waiting.
#[derive(Debug, Default)]
struct StepClock {
    /// The time the next read returns.
    now: AtomicU64,
    /// How far each read moves the clock.
    step: AtomicU64,
}

impl Clock for StepClock {
    fn now_ms(&self) -> u64 {
        self.now
            .fetch_add(self.step.load(Ordering::SeqCst), Ordering::SeqCst)
    }
}

/// Runs one pass that costs [`PASS_COST_MS`] and returns when it ended.
async fn costly_pass(
    task: &mut SchedulerTaskState,
    clock: &StepClock,
    inputs: &mut SchedulerInputs,
) -> Result<u64> {
    task.last_announced_generation = Some(task.session.lock().await.generation());
    task.debouncer.push(inputs.root.path().join(UNTRACKED_PATH));
    clock.now.store(QUIET_MS, Ordering::SeqCst);
    clock.step.store(PASS_COST_MS, Ordering::SeqCst);
    task.maybe_dispatch().await;
    clock.step.store(FROZEN, Ordering::SeqCst);
    assert_completed_pass(&mut inputs.states, &mut inputs.reports)?;
    Ok(clock
        .now
        .load(Ordering::SeqCst)
        .saturating_sub(PASS_COST_MS))
}

/// [LIVE-SCHEDULER-REST] A pass that cost a second holds the next one back
/// for `REST_FACTOR` seconds, and the change that waited then runs.
#[tokio::test]
async fn a_costly_pass_holds_the_next_one_back_for_its_rest() -> Result<()> {
    let clock = Arc::new(StepClock::default());
    let shared: Arc<dyn Clock> = Arc::<StepClock>::clone(&clock);
    let (mut task, mut inputs) = scheduler_fixture_on(tempfile::tempdir()?, shared)?;
    let ended = costly_pass(&mut task, &clock, &mut inputs).await?;
    let rested = ended.saturating_add(REST_FACTOR.saturating_mul(PASS_COST_MS));
    let waits = [
        QUIET_MS,
        PASS_COST_MS,
        rested.saturating_sub(ended).saturating_sub(ONE_MS),
    ];
    task.debouncer.push(inputs.root.path().join(UNTRACKED_PATH));
    for waited in waits {
        clock
            .now
            .store(ended.saturating_add(waited), Ordering::SeqCst);
        task.maybe_dispatch().await;
        assert!(
            matches!(inputs.states.try_recv(), Err(TryRecvError::Empty)),
            "a pass started {waited} ms into a rest of {REST_FACTOR} x {PASS_COST_MS} ms"
        );
        assert!(task.debouncer.has_pending(), "the waiting change is kept");
    }
    clock.now.store(rested, Ordering::SeqCst);
    task.maybe_dispatch().await;
    assert_completed_pass(&mut inputs.states, &mut inputs.reports)?;
    assert!(!task.debouncer.has_pending(), "the waiting change ran");
    Ok(())
}

/// Simulates a cold-pass commit bumping generation and broadcasting `report/changed`.
async fn broadcast_out_of_band(
    task: &SchedulerTaskState,
    inputs: &mut SchedulerInputs,
    next_generation: u64,
) -> Result<()> {
    let report = task.session.lock().await.report();
    let delta = crate::ReportDelta::between(None, next_generation, report.as_ref());
    let note = ReportChangedNotification {
        generation: next_generation,
        summary: ChangeSummary::from_delta(&delta),
    };
    broadcast_report_changed(&task.report_changed, note);
    assert_eq!(inputs.reports.try_recv()?.generation, next_generation);
    Ok(())
}

/// [LIVE-SCHEDULER-NOOP] Out-of-band `report/changed` broadcasts advance the
/// scheduler's baseline so the next no-op pass stays silent, while an
/// unbroadcast generation bump is still announced.
#[tokio::test]
async fn out_of_band_broadcast_suppresses_spurious_noop_announcement() -> Result<()> {
    let (mut task, mut inputs) = scheduler_fixture(tempfile::tempdir()?)?;
    task.last_announced_generation = Some(0);
    let current = task.session.lock().await.generation();
    broadcast_out_of_band(&task, &mut inputs, current).await?;

    task.debouncer.push(inputs.root.path().join(UNTRACKED_PATH));
    task.dispatch_pending().await;
    assert_completed_pass(&mut inputs.states, &mut inputs.reports)?;

    // An unbroadcast generation advance (e.g. `refresh_if_stale`) must still
    // be announced on the following pass.
    task.last_announced_generation = Some(0);
    task.debouncer.push(inputs.root.path().join(UNTRACKED_PATH));
    task.dispatch_pending().await;
    assert!(matches!(
        inputs.states.try_recv()?,
        AnalysisState::Running { .. }
    ));
    assert!(matches!(inputs.states.try_recv()?, AnalysisState::Idle));
    assert_eq!(inputs.reports.try_recv()?.generation, current);
    Ok(())
}

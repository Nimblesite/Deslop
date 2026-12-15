//! [LIVE-CACHE-SEED-READINESS] A prepared pipeline is not ready before commit.

use super::*;

const QUEUED_PATH: &str = "Queued.cs";
const EMPTY_SOURCE: &str = "";
const FIXTURE_FILE_COUNT: usize = 2;
const ADDED_FILE_COUNT: usize = 1;
const FAILURE_MESSAGE: &str = "cold startup failed";
const CONFIG_FILE: &str = ".deslop.toml";
const BROKEN_CONFIG: &str = "[threshold]\nmax_duplication_percent = 3.5%\n";
const GENERATION_POINTER: &str = "/params/generation";
const MESSAGE_POINTER: &str = "/params/message";

/// Shared error boundary for the startup lifecycle fixture.
type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Requires the original failure state and diagnostic on every delivery.
async fn assert_failure(socket: &mut ClientSocket, expected: &str) -> TestResult {
    let frame = state_frame(socket, ERRORED_STATE, "a failed cold pass reports errored").await?;
    assert_eq!(
        frame.pointer(METHOD_POINTER).and_then(Value::as_str),
        Some(ANALYSIS_STATE)
    );
    assert_eq!(
        frame.pointer(MESSAGE_POINTER).and_then(Value::as_str),
        Some(expected)
    );
    Ok(())
}

/// A fresh workspace seeded for the cold pass: the startup state it
/// reports through, the session the pass commits into, and the fixture.
struct SeededStartup {
    root: tempfile::TempDir,
    startup: Arc<Mutex<AnalysisState>>,
    session: Arc<Mutex<AnalysisSession>>,
    fixture: RefreshFixture,
}

/// Seeds a fresh workspace so the cold pass must install its real pipeline.
async fn seeded_startup() -> TestResult<SeededStartup> {
    let root = tempfile::tempdir()?;
    let startup = new_startup_state(startup_pass(AnalysisPass::FullScan));
    let fixture = seeded_refresh(root.path(), Arc::clone(&startup)).await?;
    let session = Arc::clone(&fixture.task.session);
    Ok(SeededStartup {
        root,
        startup,
        session,
        fixture,
    })
}

/// [LIVE-CACHE-SEED-READINESS] Failed cold work remains failed for late clients.
#[tokio::test]
async fn late_initialization_preserves_the_cold_refresh_error() -> TestResult {
    let SeededStartup {
        root: _,
        startup,
        session,
        mut fixture,
    } = seeded_startup().await?;
    let client = fixture.task.client.clone();
    let error = LiveError::SchedulerBusy {
        message: FAILURE_MESSAGE.to_owned(),
    };
    let expected = error.to_string();
    assert!(!finish_refresh(&fixture.task, Err(error)).await);
    assert_failure(&mut fixture.socket, &expected).await?;
    assert!(session.lock().await.is_seed_only());
    push_initial_state(&client, &startup).await;
    let failed = assert_failure(&mut fixture.socket, &expected).await;
    drop((client, fixture.socket, session, startup));
    failed
}

/// Opens a persisted seed so the cold pass must install its real pipeline.
async fn seeded_refresh(
    root: &Path,
    startup: Arc<Mutex<AnalysisState>>,
) -> TestResult<RefreshFixture> {
    persist_first_pass(root).await?;
    let fixture = refresh_fixture(root, startup)?;
    assert!(fixture.seeded);
    assert!(fixture.task.session.lock().await.is_seed_only());
    Ok(fixture)
}

/// Adds an event after the prepared cold snapshot, requiring replay at commit.
fn queue_new_file(session: &mut AnalysisSession, root: &Path) -> TestResult<usize> {
    let changed = root.join(QUEUED_PATH);
    std::fs::write(&changed, EMPTY_SOURCE)?;
    let _delta = session.apply_changes(&[changed])?;
    session
        .report()
        .files_analysed
        .checked_add(ADDED_FILE_COUNT)
        .ok_or_else(|| std::io::Error::other("fixture file count exceeds usize").into())
}

/// Checks ordered completion notifications and the fully replayed session.
async fn assert_committed(
    session: &Mutex<AnalysisSession>,
    startup: &Mutex<AnalysisState>,
    socket: &mut ClientSocket,
    expected_files: usize,
) -> TestResult {
    let changed = next_client_frame(socket).await?;
    assert_eq!(
        changed.pointer(METHOD_POINTER).and_then(Value::as_str),
        Some(REPORT_CHANGED)
    );
    let _idle = state_frame(socket, IDLE_STATE, "commit reports idle").await?;
    assert!(matches!(*startup.lock().await, AnalysisState::Idle));
    let guard = session.lock().await;
    assert!(!guard.is_seed_only());
    assert_eq!(guard.report().files_analysed, expected_files);
    Ok(())
}

/// A late editor sees Running while commit is blocked on the session lock.
async fn assert_initial_running(
    client: &Client,
    startup: &Mutex<AnalysisState>,
    socket: &mut ClientSocket,
) -> TestResult {
    assert!(
        matches!(*startup.lock().await, AnalysisState::Running { .. }),
        "a cold pass waiting to commit must remain active"
    );
    push_initial_state(client, startup).await;
    let _initial = state_frame(
        socket,
        RUNNING_STATE,
        "a cold pass waiting to commit reports running",
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn cold_pass_remains_active_until_pending_changes_are_committed() -> TestResult {
    let SeededStartup {
        root,
        startup,
        session,
        mut fixture,
    } = seeded_startup().await?;
    let pipeline = initialise_in_background(&fixture.task).await?;
    let mut guard = session.lock().await;
    let expected_files = queue_new_file(&mut guard, root.path())?;
    let client = fixture.task.client.clone();
    let mut completion = Box::pin(finish_refresh(&fixture.task, Ok(pipeline)));
    assert!(futures::poll!(completion.as_mut()).is_pending());
    assert_initial_running(&client, &startup, &mut fixture.socket).await?;
    drop(guard);
    let (installed, committed) = tokio::join!(
        completion,
        assert_committed(&session, &startup, &mut fixture.socket, expected_files)
    );
    assert!(installed, "the cold pass must install");
    committed
}

/// [LIVE-CONFIG-STARTUP] Saving a fixed config runs the failed first scan again
/// exactly once: readers stop hearing the old failure while it runs, and the
/// save that started it is not analysed a second time on top of its result.
#[tokio::test]
async fn saving_the_config_restarts_a_failed_first_scan_once() -> TestResult {
    let root = tempfile::tempdir()?;
    let config = root.path().join(CONFIG_FILE);
    let startup = new_startup_state(startup_pass(AnalysisPass::FullScan));
    let mut fixture = refresh_fixture(root.path(), Arc::clone(&startup))?;
    let (task, socket) = (&fixture.task, &mut fixture.socket);
    std::fs::write(&config, BROKEN_CONFIG)?;
    let failure = initialise_in_background(task).await;
    let message = failure.as_ref().err().map(ToString::to_string);
    let message = message.ok_or("a broken config must fail the scan")?;
    assert!(message.contains(CONFIG_FILE), "{message}");
    assert!(!finish_refresh(task, failure).await);
    assert_failure(socket, &message).await?;
    assert_eq!(task.service.first_report_status(), Some(Err(message)));

    std::fs::write(&config, EMPTY_SOURCE)?;
    let _queued = task.session.lock().await.apply_changes(&[config])?;
    assert!(restart_after_config_change(task).await);
    let _running = state_frame(socket, RUNNING_STATE, "the retry is announced").await?;
    assert_eq!(
        task.service.first_report_status(),
        None,
        "in progress again"
    );
    assert!(matches!(
        *startup.lock().await,
        AnalysisState::Running { .. }
    ));

    let retried = initialise_in_background(task).await;
    let (installed, report) =
        tokio::join!(finish_refresh(task, retried), next_client_frame(socket));
    assert!(installed, "the fixed config must install a report");
    assert_eq!(
        report?.pointer(GENERATION_POINTER).and_then(Value::as_u64),
        Some(1),
        "the save that started the scan must not trigger a second pass"
    );
    let _idle = state_frame(socket, IDLE_STATE, "the retry settles").await?;
    assert_eq!(task.service.first_report_status(), Some(Ok(())));

    task.session.lock().await.config_changed().notify_one();
    assert!(
        !restart_after_config_change(task).await,
        "an installed session has nothing to restart"
    );
    Ok(())
}

/// [LIVE-CACHE-SEED] A manual refresh can finish while the first scan is still
/// running. The older scan then has nothing to add: installing it would put
/// back files as they were before the refresh and lose every later save.
#[tokio::test]
async fn a_first_scan_overtaken_by_a_refresh_never_replaces_newer_results() -> TestResult {
    let root = tempfile::tempdir()?;
    let startup = new_startup_state(startup_pass(AnalysisPass::FullScan));
    let mut fixture = refresh_fixture(root.path(), Arc::clone(&startup))?;
    let (task, socket) = (&fixture.task, &mut fixture.socket);
    let overtaken = initialise_in_background(task).await;

    let refreshed = crate::commands::run_full_refresh(&task.service).await?;
    assert!(refreshed.recovered, "the refresh supplied the first report");
    let saved = root.path().join(QUEUED_PATH);
    std::fs::write(&saved, EMPTY_SOURCE)?;
    let _delta = task.session.lock().await.apply_changes(&[saved])?;
    let (generation, report) = {
        let guard = task.session.lock().await;
        (guard.generation(), guard.report())
    };

    let failed = LiveError::SchedulerBusy {
        message: FAILURE_MESSAGE.to_owned(),
    };
    assert!(finish_refresh(task, Err(failed)).await);
    let _idle = state_frame(socket, IDLE_STATE, "its failure spoils nothing").await?;
    assert_eq!(task.service.first_report_status(), Some(Ok(())));

    assert!(finish_refresh(task, overtaken).await);
    let _idle = state_frame(socket, IDLE_STATE, "the overtaken scan still settles").await?;
    let guard = task.session.lock().await;
    assert_eq!(
        guard.generation(),
        generation,
        "nothing newer was published"
    );
    assert!(
        Arc::ptr_eq(&guard.report(), &report),
        "the newer report stays"
    );
    drop(guard);
    assert_eq!(report.files_analysed, FIXTURE_FILE_COUNT + ADDED_FILE_COUNT);
    Ok(())
}

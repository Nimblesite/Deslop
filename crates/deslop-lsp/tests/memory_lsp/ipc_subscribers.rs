//! [LIVE-IPC-SOCKET] [LSPKIT-ADOPT-LEAKS] A `report/subscribe` client that
//! disconnects is released at once: its broadcast receiver, socket and thread
//! end with the connection, never with the next generation.
//!
//! The subscribe loop forwards `report/changed` frames to a client and notices
//! a vanished client only when a frame it tries to write fails. Until then each
//! departed subscriber holds its parked OS thread, both socket descriptors and
//! its reader buffer: an MCP server that exits leaves one behind for as long
//! as the workspace stays untouched, and a session that outlives many MCP
//! servers collects one per server ever started ([LSP-IPC]).

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
    sync::{Arc, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{ensure, Context, Result};
use deslop_core::live::transport::IpcMode;
use deslop_core::{
    embedding::{test_support::StubProvider, EmbeddingProvider},
    live::{transport::socket_path, AnalysisSession, LiveService, ReportChangedNotification},
};
use deslop_lsp::ipc::IpcServer;
use tokio::sync::{broadcast, Mutex as AsyncMutex};

use super::{ALLOCATOR, MEASURING, MIN_NODES, RESIDENT_FILES, SETTLED};

/// Subscribers that connect, read their acknowledgement and disconnect.
const SUBSCRIBER_CYCLES: usize = 24;

/// Heap the cycles may leave behind once every subscriber is gone: far below
/// one parked reader's buffer, let alone a thread's worth of bookkeeping.
const MAX_GROWTH_BYTES: usize = 4096;

/// How long a disconnected subscriber has to be released before the test
/// calls it retained.
const RELEASE_DEADLINE: Duration = Duration::from_secs(10);

/// Gap between checks of the broadcast receiver count.
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// The subscribe request a long-lived IPC client opens with.
const SUBSCRIBE_REQUEST: &[u8] =
    b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"report/subscribe\",\"params\":{}}\n";

/// The acknowledgement a subscriber reads before the server forwards frames.
const SUBSCRIBED_MARKER: &str = "\"subscribed\":true";

/// Connects, subscribes, reads the acknowledgement and disconnects.
fn subscribe_and_disconnect(root: &Path) -> Result<()> {
    let mut stream = UnixStream::connect(socket_path(root)).context("connect subscriber")?;
    stream
        .write_all(SUBSCRIBE_REQUEST)
        .context("write subscribe request")?;
    stream.flush().context("flush subscribe request")?;
    let mut reader = BufReader::new(stream);
    let mut acknowledgement = String::new();
    let _bytes = reader
        .read_line(&mut acknowledgement)
        .context("read subscribe acknowledgement")?;
    let acknowledged = acknowledgement.contains(SUBSCRIBED_MARKER);
    drop(reader);
    ensure!(acknowledged, "subscribe acknowledgement: {acknowledgement}");
    Ok(())
}

/// Runs `probe` until it yields, stopping once `deadline` has elapsed.
fn poll_until<T>(deadline: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(observed) = probe() {
            return Some(observed);
        }
        if start.elapsed() >= deadline {
            return None;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// A service over a seeded workspace, and the root it serves.
fn seeded_service(root: &Path) -> Result<Arc<LiveService>> {
    RESIDENT_FILES
        .iter()
        .try_for_each(|name| super::write_class(root, name, SETTLED))?;
    let provider: Arc<dyn EmbeddingProvider> = Arc::new(StubProvider::new());
    let session = AnalysisSession::new(root.to_path_buf(), MIN_NODES, false, None, provider)
        .context("session")?;
    Ok(Arc::new(LiveService::new(Arc::new(AsyncMutex::new(
        session,
    )))))
}

/// What the server still holds once every departed subscriber has had
/// [`RELEASE_DEADLINE`] to go.
#[derive(Clone, Copy)]
struct Retention {
    /// Heap before the measured cycles.
    warm_heap: usize,
    /// Broadcast receivers still held once the deadline passed.
    held: usize,
    /// Heap the measured cycles left behind once the deadline passed.
    grown: usize,
}

/// Starts the production IPC server over a seeded service on `root`.
fn started_server(
    root: &Path,
    report_changed: &broadcast::Sender<ReportChangedNotification>,
) -> Result<IpcServer> {
    let service = seeded_service(root)?;
    IpcServer::start(root, IpcMode::Unix, service, report_changed.clone())
        .context("start ipc server")
}

/// Waits until the server releases every receiver, then until its heap is back.
fn await_release(report_changed: &broadcast::Sender<ReportChangedNotification>, warm_heap: usize) {
    let released = poll_until(RELEASE_DEADLINE, || {
        (report_changed.receiver_count() == 0).then_some(())
    });
    if released.is_some() {
        let _settled = poll_until(RELEASE_DEADLINE, || {
            (ALLOCATOR.current_usage().saturating_sub(warm_heap) <= MAX_GROWTH_BYTES).then_some(())
        });
    }
}

/// Runs one warm cycle and the measured cycles, then gives the server until
/// the deadline to release every receiver and, once it has, to free its heap.
fn subscriber_retention(
    report_changed: &broadcast::Sender<ReportChangedNotification>,
) -> Result<Retention> {
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let server = started_server(root, report_changed)?;
    subscribe_and_disconnect(root)?;
    let warm_heap = ALLOCATOR.current_usage();
    (0..SUBSCRIBER_CYCLES).try_for_each(|_| subscribe_and_disconnect(root))?;
    await_release(report_changed, warm_heap);
    let held = report_changed.receiver_count();
    let grown = ALLOCATOR.current_usage().saturating_sub(warm_heap);
    drop(server);
    Ok(Retention {
        warm_heap,
        held,
        grown,
    })
}

/// Requires every departed subscriber to have been released, leaving no heap.
fn assert_released(retention: &Retention) -> Result<()> {
    let Retention {
        warm_heap,
        held,
        grown,
    } = *retention;
    ensure!(
        held == 0,
        "{SUBSCRIBER_CYCLES} subscribers disconnected, yet the server still holds {held} broadcast receivers {RELEASE_DEADLINE:?} later: a departed subscriber is only released by the next generation"
    );
    ensure!(
        grown <= MAX_GROWTH_BYTES,
        "{SUBSCRIBER_CYCLES} subscribers that connected and disconnected left {grown} more heap bytes held (from {warm_heap}): past the {MAX_GROWTH_BYTES}-byte bound"
    );
    Ok(())
}

#[test]
fn disconnected_subscribers_release_their_receiver_without_a_generation_bump() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("runtime")?;
    runtime.block_on(async {
        // The sender alone keeps the channel open, so every receiver the
        // count sees is one the server holds for a subscriber.
        let (report_changed, _) =
            broadcast::channel::<ReportChangedNotification>(SUBSCRIBER_CYCLES);
        let retention = subscriber_retention(&report_changed)?;
        assert_released(&retention)
    })
}

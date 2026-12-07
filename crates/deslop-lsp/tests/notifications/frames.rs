//! The frame-level harness the notification suites share: a live server
//! fixture, a background frame reader, and request/notification waits.

use super::*;

/// A live server on a copied workspace, past the handshake, with its frames
/// decoded on a background thread and its first `deslop/reportGet` in hand.
/// Field order is drop order: stdin closes first so the server sees EOF,
/// the guard then reaps it, and only then does the workspace go.
pub(crate) struct LiveFixture {
    /// The child's stdin, held open for the server's lifetime.
    pub stdin: ChildStdin,
    /// Decoded server frames.
    pub frames: Receiver<FrameResult>,
    /// The first `deslop/reportGet` response.
    pub initial: serde_json::Value,
    /// Reaps the child on drop.
    _guard: LspGuard,
    /// The copied workspace; deleted on drop.
    pub workspace: tempfile::TempDir,
}

impl LiveFixture {
    /// Copies `fixture`, starts a guarded server on it, completes the
    /// handshake, and reads the first report.
    pub fn open(fixture: &str) -> Result<Self> {
        Self::on_workspace(copy_fixture(fixture)?)
    }

    /// As [`Self::open`], requiring the first report to hold duplicate
    /// clusters so a later "nothing was removed" can only be the server's.
    pub fn open_with_clusters(fixture: &str) -> Result<Self> {
        let live = Self::open(fixture)?;
        ensure!(
            cluster_count(&live.initial) > 0,
            "{fixture} fixture must start with duplicate clusters"
        );
        Ok(live)
    }

    /// Starts a guarded server on the already-prepared `workspace`,
    /// completes the handshake, and reads the first report.
    pub fn on_workspace(workspace: tempfile::TempDir) -> Result<Self> {
        let (guard, stdin, frames, initial) = spawn_lsp_with_initial_report(workspace.path())?;
        Ok(Self {
            stdin,
            frames,
            initial,
            _guard: guard,
            workspace,
        })
    }

    /// The path of `file` inside the workspace.
    pub fn path(&self, file: &str) -> PathBuf {
        self.workspace.path().join(file)
    }

    /// Saves `file` inside the workspace with `text` and returns the
    /// `deslop/reportChanged` the watcher must push for it.
    pub fn save_awaiting_change(&mut self, file: &str, text: &str) -> Result<serde_json::Value> {
        let previous = self.generation()?;
        fs::write(self.path(file), text)?;
        changed_frame_after(&self.frames, previous)
    }

    /// Writes `text` to `file`, tells the server through
    /// `workspace/didChangeWatchedFiles` as a client does, and waits for the
    /// resulting `deslop/reportChanged`.
    pub fn save_notifying_change(&mut self, file: &str, text: &str) -> Result<serde_json::Value> {
        let previous = self.generation()?;
        let path = self.path(file);
        fs::write(&path, text)?;
        write_frame(&mut self.stdin, &watched_file_changed(&path)?)?;
        changed_frame_after(&self.frames, previous)
    }

    /// The current published generation without requesting a scan.
    pub fn generation(&mut self) -> Result<u64> {
        generation(&mut self.stdin, &self.frames)
    }

    /// Sends `method` and returns the paired response frame.
    pub fn call(&mut self, method: &str, params: &serde_json::Value) -> Result<serde_json::Value> {
        request_response(&mut self.stdin, &self.frames, method, params)
    }

    /// Waits for a `deslop/reportChanged` strictly newer than `previous`.
    pub fn changed_after(&self, previous: u64) -> Result<u64> {
        changed_after(&self.frames, previous)
    }
}

/// Requests the current live report over a frame channel.
pub(crate) fn report_get(
    stdin: &mut ChildStdin,
    frames: &Receiver<FrameResult>,
) -> Result<serde_json::Value> {
    request_response(stdin, frames, "deslop/reportGet", &serde_json::json!({}))
}

/// Drives the `initialize` handshake over a frame channel.
fn frame_handshake(stdin: &mut ChildStdin, frames: &Receiver<FrameResult>) -> Result<()> {
    let (init_id, init) = initialize_request()?;
    let _init = send_and_recv_frame(stdin, frames, init_id, &init)?;
    Ok(())
}

/// Spawns a guarded LSP, starts its frame reader, completes the handshake, and
/// returns the guard, stdin, frame channel, and the initial `deslop/reportGet`.
fn spawn_lsp_with_initial_report(
    workspace: &Path,
) -> Result<(
    LspGuard,
    ChildStdin,
    Receiver<FrameResult>,
    serde_json::Value,
)> {
    let (guard, mut stdin, stdout) = spawn_lsp_guarded(workspace)?;
    let frames = spawn_frame_reader(stdout);
    frame_handshake(&mut stdin, &frames)?;
    let initial = report_get(&mut stdin, &frames)?;
    Ok((guard, stdin, frames, initial))
}

/// Reads frames on a background thread so tests can time out waiting
/// for notifications without blocking forever on stdout.
pub(crate) fn spawn_frame_reader(mut stdout: BufReader<ChildStdout>) -> Receiver<FrameResult> {
    let (tx, rx) = mpsc::channel();
    let _reader = std::thread::spawn(move || loop {
        let frame = read_frame(&mut stdout).map_err(|error| error.to_string());
        if tx.send(frame).is_err() {
            break;
        }
    });
    rx
}

/// Sends a request and waits for the matching response from a frame channel.
fn send_and_recv_frame(
    stdin: &mut ChildStdin,
    frames: &Receiver<FrameResult>,
    id: i64,
    payload: &str,
) -> Result<serde_json::Value> {
    write_frame(stdin, payload)?;
    recv_response(frames, id, CHANGE_TIMEOUT)
}

/// Builds, sends, and receives a JSON-RPC request.
pub(crate) fn request_response(
    stdin: &mut ChildStdin,
    frames: &Receiver<FrameResult>,
    method: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value> {
    let (id, payload) = request(method, params)?;
    send_and_recv_frame(stdin, frames, id, &payload)
}

/// Waits until a response with `id` arrives.
fn recv_response(
    frames: &Receiver<FrameResult>,
    id: i64,
    timeout: Duration,
) -> Result<serde_json::Value> {
    let deadline = deadline_after(timeout)?;
    loop {
        let frame = recv_next(frames, deadline, &format!("response id {id}"))?;
        if frame.get("id").and_then(serde_json::Value::as_i64) == Some(id) {
            return Ok(frame);
        }
    }
}

/// The next `method` notification within `timeout`, required to carry
/// `level` for `why`; returns its message text.
pub(crate) fn message_of_type(
    frames: &Receiver<FrameResult>,
    method: &str,
    timeout: Duration,
    level: u64,
    why: &str,
) -> Result<String> {
    let frame = recv_method(frames, method, timeout)?;
    let message_type = json_u64(&frame, "/params/type")?;
    ensure!(message_type == level, "{why}, got {message_type}: {frame}");
    Ok(json_str(&frame, "/params/message")?.to_owned())
}

/// Waits until a notification with `method` arrives.
pub(crate) fn recv_method(
    frames: &Receiver<FrameResult>,
    method: &str,
    timeout: Duration,
) -> Result<serde_json::Value> {
    let deadline = deadline_after(timeout)?;
    loop {
        let frame = recv_next(frames, deadline, method)?;
        if frame.get("method").and_then(serde_json::Value::as_str) == Some(method) {
            return Ok(frame);
        }
    }
}

fn deadline_after(timeout: Duration) -> Result<Instant> {
    Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| anyhow!("timeout duration is too large"))
}

/// Receives one frame before `deadline`.
fn recv_next(
    frames: &Receiver<FrameResult>,
    deadline: Instant,
    label: &str,
) -> Result<serde_json::Value> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    ensure!(!remaining.is_zero(), "timed out waiting for {label}");
    let frame = frames
        .recv_timeout(remaining)
        .map_err(|_error| anyhow!("timed out waiting for {label}"))?;
    frame.map_err(|error| anyhow!(error))
}

/// The current published generation, read from `report/delta` over
/// `[0, now]` without requesting a scan.
pub(crate) fn generation(stdin: &mut ChildStdin, frames: &Receiver<FrameResult>) -> Result<u64> {
    let params = serde_json::json!({ (SINCE_GENERATION): ZERO_GENERATION });
    json_u64(
        &request_response(stdin, frames, REPORT_DELTA, &params)?,
        DELTA_GENERATION,
    )
}

/// Awaits a `deslop/reportChanged` with a generation strictly newer than
/// `previous`, within [`REPORT_TIMEOUT`]; re-announcements of the current
/// generation (buffer acknowledgements) are skipped.
pub(crate) fn changed_after(frames: &Receiver<FrameResult>, previous: u64) -> Result<u64> {
    json_u64(&changed_frame_after(frames, previous)?, NOTIFIED_GENERATION)
}

/// Returns the edit's frame even if the initial report notification was still in transit.
fn changed_frame_after(frames: &Receiver<FrameResult>, previous: u64) -> Result<serde_json::Value> {
    let deadline = Instant::now()
        .checked_add(REPORT_TIMEOUT)
        .ok_or_else(|| anyhow!("deadline overflow"))?;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let frame = recv_method(frames, REPORT_CHANGED, remaining)?;
        let next = json_u64(&frame, NOTIFIED_GENERATION)?;
        if next > previous {
            return Ok(frame);
        }
    }
}

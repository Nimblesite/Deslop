//! The one polling clock LSP test binaries wait on, shared by `#[path]` so a
//! binary with its own allocator need not pull in the whole `common` module.

use std::time::{Duration, Instant};

use anyhow::Result;

/// Gap between two probes.
pub const PROBE_INTERVAL: Duration = Duration::from_millis(50);

/// Calls `probe` every [`PROBE_INTERVAL`] until it yields a value, or gives up
/// once `timeout` has elapsed.
pub fn poll_until<T>(timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    poll_result(timeout, || Ok(probe())).unwrap_or(None)
}

/// Calls `probe` every [`PROBE_INTERVAL`] until it yields `Some`, `timeout`
/// elapses (`Ok(None)`), or the probe fails (`Err`).
pub fn poll_result<T>(
    timeout: Duration,
    mut probe: impl FnMut() -> Result<Option<T>>,
) -> Result<Option<T>> {
    let start = Instant::now();
    loop {
        if let Some(observed) = probe()? {
            return Ok(Some(observed));
        }
        if start.elapsed() >= timeout {
            return Ok(None);
        }
        std::thread::sleep(PROBE_INTERVAL);
    }
}

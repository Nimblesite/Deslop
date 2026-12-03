//! The one polling clock LSP test binaries wait on, shared by `#[path]` so a
//! binary with its own allocator need not pull in the whole `common` module.

use std::time::{Duration, Instant};

/// Gap between two probes.
pub const PROBE_INTERVAL: Duration = Duration::from_millis(50);

/// Calls `probe` every [`PROBE_INTERVAL`] until it yields a value, or gives up
/// once `timeout` has elapsed.
pub fn poll_until<T>(timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(observed) = probe() {
            return Some(observed);
        }
        if start.elapsed() >= timeout {
            return None;
        }
        std::thread::sleep(PROBE_INTERVAL);
    }
}

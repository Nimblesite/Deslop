//! Shared observability arithmetic ([PIPELINE-OBSERVABILITY-STAGES]).
//!
//! Saturating event counters and elapsed-time conversions used by the
//! aggregate stage events. One definition so every stage reports time
//! and counts the same way.

use std::time::{Duration, Instant};

/// Adds one to a saturating event counter.
pub fn bump(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

/// Elapsed whole milliseconds since `started`, saturating.
#[must_use]
pub fn elapsed_ms(started: Instant) -> u64 {
    duration_ms(started.elapsed())
}

/// A duration as saturated whole milliseconds.
#[must_use]
pub fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// Bytes in one kibibyte.
#[cfg(target_os = "linux")]
const KIB: u64 = 1 << 10;
/// Bytes in one mebibyte.
const MIB: u64 = 1 << 20;

/// The process's physical footprint in MiB, read in-process from the
/// kernel's own accounting ([OBSERVE-FOOTPRINT]): macOS
/// `phys_footprint` (the figure Activity Monitor shows, compressed and
/// swapped pages included), Linux resident plus swapped, Windows
/// private commit. `None` when the query fails. Called at stage
/// boundaries only ([PERF-FLUTTER-TODO-MEMORY]).
#[must_use]
pub fn footprint_mib() -> Option<u64> {
    process_footprint_bytes(std::process::id()).map(|bytes| bytes / MIB)
}

/// Physical footprint in bytes for process `pid` ([OBSERVE-FOOTPRINT],
/// [LIVE-SCHEDULER-HEAP-RETURN]). Returns `None` when the OS refuses the
/// query or does not expose cross-process accounting on this platform.
#[cfg(target_os = "macos")]
#[must_use]
pub fn process_footprint_bytes(pid: u32) -> Option<u64> {
    let pid = i32::try_from(pid).ok()?;
    libproc::pid_rusage::pidrusage::<libproc::pid_rusage::RUsageInfoV2>(pid)
        .ok()
        .map(|usage| usage.ri_phys_footprint)
}

/// Physical footprint in bytes for process `pid`: Linux `VmRSS` plus
/// `VmSwap` from `/proc/{pid}/status`.
#[cfg(target_os = "linux")]
#[must_use]
pub fn process_footprint_bytes(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kibibytes = |key: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
    };
    let resident = kibibytes("VmRSS:")?;
    Some(
        resident
            .saturating_add(kibibytes("VmSwap:").unwrap_or(0))
            .saturating_mul(KIB),
    )
}

/// Physical footprint in bytes for process `pid`: Windows private commit
/// (`PrivateUsage`) for the current process.
#[cfg(windows)]
#[must_use]
pub fn process_footprint_bytes(pid: u32) -> Option<u64> {
    if pid != std::process::id() {
        return None;
    }
    let counters = winsafe::HPROCESS::GetCurrentProcess()
        .GetProcessMemoryInfo()
        .ok()?;
    u64::try_from(counters.PrivateUsage).ok()
}

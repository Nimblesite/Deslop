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
    footprint_bytes().map(|bytes| bytes / MIB)
}

/// macOS: `proc_pid_rusage` v2 `ri_phys_footprint` for this process.
#[cfg(target_os = "macos")]
fn footprint_bytes() -> Option<u64> {
    let pid = i32::try_from(std::process::id()).ok()?;
    libproc::pid_rusage::pidrusage::<libproc::pid_rusage::RUsageInfoV2>(pid)
        .ok()
        .map(|usage| usage.ri_phys_footprint)
}

/// Linux: `VmRSS` plus `VmSwap` from `/proc/self/status`, in bytes.
#[cfg(target_os = "linux")]
fn footprint_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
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

/// Windows: the process's private commit (`PrivateUsage`).
#[cfg(windows)]
fn footprint_bytes() -> Option<u64> {
    let counters = winsafe::HPROCESS::GetCurrentProcess()
        .GetProcessMemoryInfo()
        .ok()?;
    u64::try_from(counters.PrivateUsage).ok()
}

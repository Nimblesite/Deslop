//! [OBSERVE-FOOTPRINT] The logged memory figure is the process's own
//! physical footprint, read in-process: memory the process touches shows up
//! in it, compressed or not. When freed pages leave it is the allocator's
//! policy, not the reader's, so this test does not ask.

use anyhow::{Context, Result};
use deslop_core::observe::footprint_mib;

/// Memory the test touches, in MiB.
const TOUCHED_MIB: u64 = 256;
/// Share of the touched memory the figure must see, in percent. The rest is
/// slack for pages the kernel compresses or other threads free meanwhile.
const MIN_SEEN_PERCENT: u64 = 90;
/// Most the figure may overshoot the touched memory by, in MiB: other tests
/// in this binary allocate while this one measures.
const MAX_OVERSHOOT_MIB: u64 = 64;
/// Bytes in one MiB.
const MIB: usize = 1 << 20;
/// One page; touching one byte per page commits the page.
const PAGE: usize = 4096;
/// Scale for percentages.
const PERCENT: u64 = 100;

/// The process's footprint now.
fn footprint() -> Result<u64> {
    footprint_mib().context("footprint is readable in-process")
}

#[test]
fn footprint_sees_memory_the_process_touches() -> Result<()> {
    let _turn = super::MEASURING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = footprint()?;
    assert!(before > 0, "a running test process has a footprint");
    let bytes = usize::try_from(TOUCHED_MIB)?.saturating_mul(MIB);
    let mut touched = vec![0_u8; bytes];
    touched.iter_mut().step_by(PAGE).for_each(|byte| *byte = 1);
    let during = footprint()?;
    let grown = during.saturating_sub(before);
    assert!(
        grown.saturating_mul(PERCENT) >= TOUCHED_MIB.saturating_mul(MIN_SEEN_PERCENT),
        "touched {TOUCHED_MIB} MiB, footprint grew {grown} MiB ({before} -> {during})"
    );
    assert!(
        grown <= TOUCHED_MIB.saturating_add(MAX_OVERSHOOT_MIB),
        "touched {TOUCHED_MIB} MiB, footprint grew {grown} MiB"
    );
    let ones = touched
        .iter()
        .step_by(PAGE)
        .filter(|byte| **byte == 1)
        .count();
    assert_eq!(ones, bytes.div_ceil(PAGE));
    Ok(())
}

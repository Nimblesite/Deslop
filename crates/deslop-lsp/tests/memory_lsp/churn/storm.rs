//! [LSP-TRANSPORT-DISPATCH] Thousands of requests over one session.

use std::path::Path;

use anyhow::{Context, Result};
use deslop_lsp::server::Session;

use super::{
    super::MEASURING,
    ALLOCATOR, EDITED_FILE, FIRST_ROUND_ID, MAX_GROWTH_BYTES, WORKER_THREADS, connected,
    drain_frames,
    reads::{editor_reads, report_get, report_reads},
    seeded_root,
};

/// Requests the warm block issues before the heap is measured.
pub(super) const WARM_REQUESTS: u32 = 400;

/// Requests the measured block issues; one leaked registration per request
/// would outweigh the bound many times over.
pub(super) const MEASURED_REQUESTS: u32 = 1200;

/// Issues `count` rounds of the cheap reads an editor polls.
pub(super) async fn poll_reads(session: &Session, root: &Path, count: u32) -> Result<()> {
    let mut next_id = FIRST_ROUND_ID;
    for _ in 0..count {
        let report = report_get(session, &mut next_id).await?;
        report_reads(session, &mut next_id, &report).await?;
        let path = root.join(EDITED_FILE);
        editor_reads(session, &mut next_id, &path, &report).await?;
    }
    Ok(())
}

/// Warm requests, measured requests, and the heap the latter left behind.
async fn storm_growth() -> Result<usize> {
    let workspace = seeded_root()?;
    let root = workspace.path();
    let (session, socket) = connected(root).await?;
    let drain = drain_frames(socket);
    poll_reads(&session, root, WARM_REQUESTS).await?;
    let warm_heap = ALLOCATOR.current_usage();
    poll_reads(&session, root, MEASURED_REQUESTS).await?;
    let grown = ALLOCATOR.current_usage().saturating_sub(warm_heap);
    drain.abort();
    Ok(grown)
}

/// [LSP-TRANSPORT-DISPATCH] Thousands of requests over one session: every
/// per-request registration the dispatcher, client and handlers keep —
/// cancellation tokens, pending replies, recorded phases — is released when
/// its reply is written.
#[test]
fn thousands_of_requests_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .enable_all()
        .build()
        .context("runtime")?;
    let grown = runtime.block_on(storm_growth())?;
    assert!(
        grown <= MAX_GROWTH_BYTES,
        "{MEASURED_REQUESTS} requests left {grown} more heap bytes held: past the {MAX_GROWTH_BYTES}-byte bound, so a request leaks"
    );
    Ok(())
}

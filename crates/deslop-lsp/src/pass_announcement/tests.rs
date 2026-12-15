//! [LIVE-PASS-KIND] A quick editor pass is silent; a slow one is an update.

use std::time::Duration;

use deslop_core::live::{AnalysisPass, AnalysisState};
use tokio::sync::broadcast::{self, error::TryRecvError};

use super::{PassAnnouncement, ANNOUNCE_AFTER};

/// Room for every state one test can produce.
const CHANNEL_SIZE: usize = 8;
/// When the fixture pass started, on the wire's millisecond clock.
const STARTED_AT_MS: u64 = 1_700_000_000_000;
/// The file one keystroke changes.
const ONE_FILE: u64 = 1;
/// What a failed pass reports.
const FAILURE: &str = "the pass failed";
/// Just short of the announcement delay.
const ONE_MS: Duration = Duration::from_millis(1);

/// The state a one-file editor pass would announce.
fn running(pass: AnalysisPass) -> AnalysisState {
    AnalysisState::Running {
        started_at_ms: STARTED_AT_MS,
        pass,
        changed_files: Some(ONE_FILE),
    }
}

/// Lets the armed timer task run up to its next await point.
async fn let_timer_run() {
    tokio::task::yield_now().await;
}

#[tokio::test(start_paused = true)]
async fn a_pass_that_finishes_quickly_says_nothing() {
    let (states, mut seen) = broadcast::channel(CHANNEL_SIZE);
    let pass = PassAnnouncement::arm(&states, running(AnalysisPass::Update));
    let_timer_run().await;
    tokio::time::advance(ANNOUNCE_AFTER.saturating_sub(ONE_MS)).await;
    let_timer_run().await;
    assert_eq!(seen.try_recv(), Err(TryRecvError::Empty));
    pass.settle(AnalysisState::Idle);
    tokio::time::advance(ANNOUNCE_AFTER).await;
    let_timer_run().await;
    assert_eq!(
        seen.try_recv(),
        Err(TryRecvError::Empty),
        "a settled pass must never announce itself late"
    );
}

#[tokio::test(start_paused = true)]
async fn a_slow_pass_is_announced_once_and_then_settles_with_its_outcome() {
    let errored = AnalysisState::Errored {
        message: FAILURE.to_owned(),
    };
    for (kind, ended) in [
        (AnalysisPass::Update, AnalysisState::Idle),
        (AnalysisPass::FullScan, AnalysisState::Idle),
        (AnalysisPass::Update, errored),
    ] {
        let (states, mut seen) = broadcast::channel(CHANNEL_SIZE);
        let pass = PassAnnouncement::arm(&states, running(kind));
        let_timer_run().await;
        tokio::time::advance(ANNOUNCE_AFTER).await;
        let_timer_run().await;
        assert_eq!(seen.try_recv(), Ok(running(kind)));
        assert_eq!(seen.try_recv(), Err(TryRecvError::Empty));
        tokio::time::advance(ANNOUNCE_AFTER).await;
        let_timer_run().await;
        assert_eq!(
            seen.try_recv(),
            Err(TryRecvError::Empty),
            "one pass is announced once however long it runs"
        );
        pass.settle(ended.clone());
        assert_eq!(
            seen.try_recv(),
            Ok(ended),
            "a failed pass never reads as ready"
        );
        assert_eq!(seen.try_recv(), Err(TryRecvError::Empty));
    }
}

//! [LIVE-PASS-KIND] A pass must not hold back its own `running`.

use std::{sync::mpsc, time::Duration};

use tokio::sync::broadcast;

use super::{broadcast_state, run_beside_readers};
use crate::live::wire::{AnalysisPass, AnalysisState};

/// Room for every state one test sends.
const CHANNEL_SIZE: usize = 8;
/// Passes run one after another, each with its own announcement.
const PASSES: u64 = 20;
/// Only a reader that is never scheduled waits this long.
const DELIVERY_LIMIT: Duration = Duration::from_secs(5);

/// The state of the pass that started at `started_at_ms`.
fn running(started_at_ms: u64) -> AnalysisState {
    AnalysisState::Running {
        started_at_ms,
        pass: AnalysisPass::Update,
        changed_files: Some(1),
    }
}

/// Each pass blocks until a reader task hands it the `running` it announced,
/// so a reader stuck behind the pass fails the delivery instead of racing it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn readers_receive_running_while_the_pass_still_runs() {
    let (states, mut reader) = broadcast::channel(CHANNEL_SIZE);
    let (delivered, received) = mpsc::channel();
    let forwarder = tokio::spawn(async move {
        while let Ok(state) = reader.recv().await {
            if delivered.send(state).is_err() {
                break;
            }
        }
    });
    let passes = tokio::spawn(async move {
        for started_at_ms in 0..PASSES {
            tokio::task::yield_now().await;
            broadcast_state(&states, running(started_at_ms));
            let seen = run_beside_readers(|| received.recv_timeout(DELIVERY_LIMIT));
            assert_eq!(
                seen,
                Ok(running(started_at_ms)),
                "the reader must hold this pass's `running` before the pass ends"
            );
        }
    });
    assert!(passes.await.is_ok(), "every pass must be announced in time");
    assert!(forwarder.await.is_ok(), "the reader must end cleanly");
}

/// A runtime with no second worker still runs the pass and returns its result.
#[tokio::test]
async fn a_current_thread_runtime_runs_the_pass_in_place() {
    let caller = std::thread::current().id();
    let ran_on = run_beside_readers(|| std::thread::current().id());
    assert_eq!(ran_on, caller);
}

/// Callers outside any runtime get the same answer.
#[test]
fn a_caller_without_a_runtime_runs_the_pass_in_place() {
    assert_eq!(run_beside_readers(|| PASSES), PASSES);
}

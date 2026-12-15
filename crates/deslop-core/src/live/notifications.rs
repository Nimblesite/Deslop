//! Push-notification helpers ([LIVE-NOTIFICATIONS]).
//!
//! Thin wrappers over [`tokio::sync::broadcast`] senders so the
//! scheduler does not have to know which subscribers exist. Slow
//! subscribers fall behind silently — broadcast channels drop the
//! oldest message rather than blocking the scheduler ([LIVE-PERF-BUDGETS]).

use tokio::{
    runtime::{Handle, RuntimeFlavor},
    sync::broadcast::Sender,
};

use super::wire::{AnalysisState, ReportChangedNotification};

/// Convenience alias for an `analysis/state` broadcaster.
pub type StateSender = Sender<AnalysisState>;
/// Convenience alias for a `report/changed` broadcaster.
pub type ReportChangedSender = Sender<ReportChangedNotification>;

/// Broadcasts a `report/changed` notification, swallowing the
/// "no active subscribers" error.
pub fn broadcast_report_changed(
    sender: &ReportChangedSender,
    notification: ReportChangedNotification,
) {
    let _result = sender.send(notification);
}

/// Broadcasts an `analysis/state` notification.
pub fn broadcast_state(sender: &StateSender, state: AnalysisState) {
    let _result = sender.send(state);
}

/// [LIVE-PASS-KIND] Runs an announced pass without holding back its own
/// announcement. A broadcast queues its reader behind the task that sent it,
/// on the same worker, where no idle worker can steal it. A pass that went
/// straight on to block that worker therefore delivered `running` only when
/// it ended. Handing the worker's queue over first lets every reader run
/// beside the pass. A current-thread runtime has no other worker to take it.
pub fn run_beside_readers<T>(pass: impl FnOnce() -> T) -> T {
    match Handle::try_current().map(|handle| handle.runtime_flavor()) {
        Ok(RuntimeFlavor::MultiThread) => tokio::task::block_in_place(pass),
        _ => pass(),
    }
}

/// The state a finished pass leaves behind: `idle`, or the failure it hit.
pub fn pass_ended<T, E: std::fmt::Display>(outcome: &Result<T, E>) -> AnalysisState {
    outcome
        .as_ref()
        .err()
        .map_or(AnalysisState::Idle, |error| AnalysisState::Errored {
            message: error.to_string(),
        })
}

#[cfg(test)]
mod tests;

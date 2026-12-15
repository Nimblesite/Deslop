//! [LIVE-PASS-KIND] Announces a pass that an editor event started.
//!
//! A keystroke's pass usually finishes before anyone could read a status
//! row, and announcing each one would make every client redraw twice per
//! keystroke for nothing. So an editor-driven pass speaks only once it has
//! run for [`ANNOUNCE_AFTER`]: a quick pass replaces the results in place and
//! says nothing, a slow one is shown as the update it is.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use deslop_core::live::{broadcast_state, AnalysisState, StateSender};
use tokio::task::JoinHandle;

/// How long an editor-driven pass runs before it is announced.
pub(crate) const ANNOUNCE_AFTER: Duration = Duration::from_millis(400);

/// Where an armed announcement stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// The pass is running and nothing has been said yet.
    Armed,
    /// `running` went out, so the pass owes an `idle`.
    Announced,
    /// The pass ended; a late timer must stay silent.
    Settled,
}

/// One editor-driven pass's pending announcement. Arm it under the session
/// lock when the pass starts and settle it before the lock is released, so
/// its `running` and its outcome can never interleave with another pass's.
#[derive(Debug)]
pub(crate) struct PassAnnouncement {
    /// The `analysis/state` stream every producer shares.
    states: StateSender,
    /// Shared with the timer so exactly one of them speaks first.
    stage: Arc<Mutex<Stage>>,
    /// The timer that announces the pass if it is still running.
    timer: JoinHandle<()>,
}

impl PassAnnouncement {
    /// Starts the clock on a pass that would be announced as `running`.
    pub(crate) fn arm(states: &StateSender, running: AnalysisState) -> Self {
        let stage = Arc::new(Mutex::new(Stage::Armed));
        let timer = tokio::spawn(announce_when_slow(
            states.clone(),
            Arc::clone(&stage),
            running,
        ));
        Self {
            states: states.clone(),
            stage,
            timer,
        }
    }

    /// Ends the pass: `ended` follows a `running` that went out, and a pass
    /// that was never announced ends as silently as it ran.
    pub(crate) fn settle(self, ended: AnalysisState) {
        self.timer.abort();
        let mut stage = self.stage.lock().unwrap_or_else(PoisonError::into_inner);
        if *stage == Stage::Announced {
            broadcast_state(&self.states, ended);
        }
        *stage = Stage::Settled;
    }
}

/// Announces `running` once the pass has outlived [`ANNOUNCE_AFTER`].
async fn announce_when_slow(states: StateSender, stage: Arc<Mutex<Stage>>, running: AnalysisState) {
    tokio::time::sleep(ANNOUNCE_AFTER).await;
    let mut stage = stage.lock().unwrap_or_else(PoisonError::into_inner);
    if *stage == Stage::Armed {
        broadcast_state(&states, running);
        *stage = Stage::Announced;
    }
}

#[cfg(test)]
mod tests;

//! First-report availability shared by editor and MCP transports ([LIVE-COLD-START]).

use tokio::sync::broadcast;

use super::{
    super::{
        notifications::{broadcast_state, run_beside_readers, StateSender},
        wire::AnalysisState,
    },
    watch, AnalysisSession, Arc, BTreeMap, LiveService, Mutex,
};

/// Room in the stream of a service nobody has pointed at a scheduler: the
/// states it announces have no reader, so one slot is all it needs.
const UNOBSERVED_STATE_CAPACITY: usize = 1;

impl LiveService {
    /// Creates a service whose transports can distinguish an unfinished first
    /// pass from a completed, genuinely empty report ([LIVE-COLD-START]).
    #[must_use]
    pub fn with_first_report(session: Arc<Mutex<AnalysisSession>>, readable: bool) -> Self {
        let (first_report, _) = watch::channel(readable.then_some(Ok(())));
        let (pass_states, _) = broadcast::channel(UNOBSERVED_STATE_CAPACITY);
        Self {
            inner: session,
            first_report,
            pass_states,
            previous_reports: Arc::new(Mutex::new(BTreeMap::new())),
            ollama_endpoint: crate::embedding::DEFAULT_OLLAMA_ENDPOINT.to_owned(),
        }
    }

    /// [LIVE-PASS-KIND] Announces this service's own passes on `states` —
    /// the scheduler's stream in a server.
    #[must_use]
    pub fn announcing_on(mut self, states: StateSender) -> Self {
        self.pass_states = states;
        self
    }

    /// The `analysis/state` stream this service's passes are announced on.
    #[must_use]
    pub const fn pass_states(&self) -> &StateSender {
        &self.pass_states
    }

    /// [LIVE-PASS-KIND] Runs a pass over the whole workspace between its
    /// `running` and its `idle` or `errored`. Call it holding the session
    /// lock: both ends then go out inside this pass's turn, and no other
    /// pass's state can land between them.
    ///
    /// # Errors
    ///
    /// Whatever `pass` returns.
    pub fn announced<T, E: std::fmt::Display>(
        &self,
        session: &mut AnalysisSession,
        started_at_ms: u64,
        pass: impl FnOnce(&mut AnalysisSession) -> Result<T, E>,
    ) -> Result<T, E> {
        broadcast_state(
            &self.pass_states,
            session.running_state(started_at_ms, None),
        );
        let outcome = run_beside_readers(|| pass(session));
        let settled =
            outcome
                .as_ref()
                .err()
                .map_or(AnalysisState::Idle, |error| AnalysisState::Errored {
                    message: error.to_string(),
                });
        broadcast_state(&self.pass_states, settled);
        outcome
    }

    /// Returns the first-pass outcome. None means analysis is still in progress.
    #[must_use]
    pub fn first_report_status(&self) -> Option<Result<(), String>> {
        self.first_report.borrow().clone()
    }

    /// Publishes the outcome before notifying readers. A failed refresh of an
    /// already valid report cannot downgrade it, while a subsequent successful
    /// refresh recovers from a failed first scan.
    pub fn finish_first_report(&self, outcome: Result<(), String>) {
        let _published = self.first_report.send_if_modified(|state| {
            if matches!(state, Some(Ok(()))) {
                return false;
            }
            let next = Some(outcome);
            if *state == next {
                return false;
            }
            *state = next;
            true
        });
    }

    /// [LIVE-CONFIG-STARTUP] Forgets a failed first scan when it starts again, so
    /// readers hear that it is in progress. A usable report is never forgotten.
    pub fn restart_first_report(&self) {
        let _restarted = self.first_report.send_if_modified(|state| {
            let failed = matches!(state, Some(Err(_)));
            if failed {
                *state = None;
            }
            failed
        });
    }

    /// Waits for a usable report, including one supplied by a valid seed.
    ///
    /// # Errors
    /// Returns the original analysis failure when the workspace cannot be read.
    pub async fn wait_first_report(&self) -> Result<(), String> {
        let mut reader = self.first_report.subscribe();
        loop {
            let outcome = reader.borrow_and_update().clone();
            if let Some(result) = outcome {
                return result;
            }
            reader.changed().await.map_err(|error| error.to_string())?;
        }
    }
}

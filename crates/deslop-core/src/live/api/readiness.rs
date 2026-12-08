//! First-report availability shared by editor and MCP transports ([LIVE-COLD-START]).

use super::{watch, AnalysisSession, Arc, BTreeMap, LiveService, Mutex};

impl LiveService {
    /// Creates a service whose transports can distinguish an unfinished first
    /// pass from a completed, genuinely empty report ([LIVE-COLD-START]).
    #[must_use]
    pub fn with_first_report(session: Arc<Mutex<AnalysisSession>>, readable: bool) -> Self {
        let (first_report, _) = watch::channel(readable.then_some(Ok(())));
        Self {
            inner: session,
            first_report,
            previous_reports: Arc::new(Mutex::new(BTreeMap::new())),
            ollama_endpoint: crate::embedding::DEFAULT_OLLAMA_ENDPOINT.to_owned(),
        }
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

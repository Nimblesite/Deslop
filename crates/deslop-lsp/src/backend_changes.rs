//! Applies a change to the live session and pushes the outcome to the
//! editor. Shared by the disk-driven path (`didChangeWatchedFiles`) and
//! the open-buffer path (`didOpen` / `didChange` / `didClose`,
//! [LIVE-OPEN-BUFFERS]) so both publish the same `deslop/reportChanged`
//! notification and the same diagnostics refresh.
use std::path::{Path, PathBuf};

use deslop_core::{
    live::{
        pass_ended, run_beside_readers, AnalysisSession, ChangeSummary, LiveError,
        ReportChangedNotification,
    },
    wire_generated::AnalysedBuffer,
    ReportDelta,
};

use super::LspBackend;
use crate::{
    cache_seed::running_now, notifications::ReportChangedLspNotification,
    pass_announcement::PassAnnouncement,
};

/// An editor event about one document changes one file.
pub(super) const ONE_FILE: usize = 1;

/// One mutation of the locked session, returning the delta it produced.
pub(super) trait SessionChange:
    FnOnce(&mut AnalysisSession) -> Result<ReportDelta, LiveError> + Send
{
}

impl<F> SessionChange for F where
    F: FnOnce(&mut AnalysisSession) -> Result<ReportDelta, LiveError> + Send
{
}

impl LspBackend {
    /// Re-runs analysis for paths that changed on disk when the editor
    /// relays file events.
    pub(super) async fn apply_changed_paths(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        self.apply_session_change(|session| session.apply_changes(paths), None, paths.len())
            .await;
    }

    /// Publishes the editor version together with the report that analysed it.
    pub(super) async fn apply_buffer_change(
        &self,
        path: &Path,
        version: i32,
        change: impl SessionChange,
    ) {
        let analysed_buffer = Some(AnalysedBuffer {
            path: path.to_path_buf(),
            version,
        });
        self.apply_session_change(change, analysed_buffer, ONE_FILE)
            .await;
    }

    /// Runs `change`, which touches `changed_files` files, against the
    /// locked session, releases the lock, and pushes the resulting report
    /// delta to the editor.
    pub(super) async fn apply_session_change(
        &self,
        change: impl SessionChange,
        analysed_buffer: Option<AnalysedBuffer>,
        changed_files: usize,
    ) {
        let outcome = self
            .run_session_change(change, analysed_buffer, changed_files)
            .await;
        match outcome {
            Ok(Some(notification)) => {
                self.client
                    .send_notification::<ReportChangedLspNotification>(notification)
                    .await;
                self.diagnostics.refresh(&self.client).await;
            }
            Ok(None) => {}
            Err(error) => tracing::error!(%error, "failed to apply session change"),
        }
    }

    /// [LIVE-OPEN-BUFFERS] The lock covers the change alone. Writing to
    /// an editor that has stopped reading can wait for ever, and no other
    /// reader of the session may wait with it.
    ///
    /// [LIVE-PASS-KIND] The pass is armed and settled inside the lock, so
    /// its `running` and `idle` can never interleave with another pass's.
    async fn run_session_change(
        &self,
        change: impl SessionChange,
        analysed_buffer: Option<AnalysedBuffer>,
        changed_files: usize,
    ) -> Result<Option<ReportChangedNotification>, LiveError> {
        let session = self.service.session();
        let mut guard = session.lock().await;
        let announcement = self.arm_announcement(&guard, changed_files);
        let committed = self
            .commit_change(&mut guard, change, analysed_buffer)
            .await;
        if let Some(announcement) = announcement {
            announcement.settle(pass_ended(&committed));
        }
        drop(guard);
        committed
    }

    /// [LIVE-PASS-KIND] Arms the announcement of the pass this change runs.
    /// Nothing is armed while the session has no pipeline: the change is
    /// only queued behind the startup pass, whose own state is already on
    /// screen ([LIVE-CACHE-SEED-READINESS]).
    fn arm_announcement(
        &self,
        session: &AnalysisSession,
        changed_files: usize,
    ) -> Option<PassAnnouncement> {
        (!session.is_seed_only()).then(|| {
            PassAnnouncement::arm(
                self.service.pass_states(),
                running_now(session, Some(changed_files)),
            )
        })
    }

    /// Applies `change`, remembers the delta baseline, and converts a
    /// non-empty delta into an LSP notification.
    async fn commit_change(
        &self,
        session: &mut AnalysisSession,
        change: impl SessionChange,
        analysed_buffer: Option<AnalysedBuffer>,
    ) -> Result<Option<ReportChangedNotification>, LiveError> {
        let previous_generation = session.generation();
        let previous_report = session.report();
        let delta = run_beside_readers(|| change(session))?;
        let acknowledged = analysed_buffer
            .and_then(|buffer| session.acknowledgement(buffer))
            .is_some();
        // [LIVE-DELTA-HISTORY] No-op passes never advance the generation;
        // skipping the baseline hash avoids redundant full-report hashing.
        if session.generation() != previous_generation {
            self.service
                .remember_snapshot(previous_generation, previous_report)
                .await;
        }
        if delta.is_empty() && !acknowledged {
            return Ok(None);
        }
        Ok(Some(ReportChangedNotification {
            generation: delta.to_generation,
            summary: ChangeSummary::from_delta(&delta),
        }))
    }
}

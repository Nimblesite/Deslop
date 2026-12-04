//! [PIPELINE-INCREMENTAL-ANALYSIS-TREES] Tree-derived answers carried
//! across live edits, so an edit parses no tree of a file it left alone.
//!
//! Two whole-corpus stages read trees for every pair or family, whatever
//! the edit touched: the exact-clone index asks whether each Merkle-equal
//! endpoint is a run of whole functions, and the informational split asks
//! whether each shape family could hold an informational pair. Both
//! answers are pure functions of the members' files, so they hold while
//! those files are unchanged.

use std::collections::HashSet;

use super::{CarriedVerdicts, FunctionRuns, VerdictPass};
use crate::{fingerprint::Fingerprint, pair::FusedCluster};

impl CarriedVerdicts {
    /// Whether the previous render kept `family` for the informational
    /// build, when no member's file changed. A kept family is one the
    /// previous render folded on the informational side.
    fn information(&self, family: &FusedCluster, fingerprints: &[Fingerprint]) -> Option<bool> {
        let unchanged = family.members.iter().all(|index| {
            fingerprints
                .get(*index)
                .is_some_and(|record| !self.changed.contains(&record.file_id))
        });
        if !unchanged {
            return None;
        }
        if self.verdicts.skipped.contains(&family.members) {
            return Some(false);
        }
        let kept = (false, family.members.clone());
        self.verdicts.folds.contains_key(&kept).then_some(true)
    }
}

impl VerdictPass {
    /// The previous render's function-run answers about unchanged files.
    pub(in super::super) fn take_function_runs(&mut self) -> FunctionRuns {
        self.carried
            .as_mut()
            .map_or_default(|carried| std::mem::take(&mut carried.verdicts.function_runs))
    }

    /// Records the function-run answers this render gave.
    pub(in super::super) fn function_runs_answered(&mut self, runs: FunctionRuns) {
        if let Some(record) = self.record.as_mut() {
            record.function_runs = runs;
        }
    }

    /// Whether the previous render kept `family` for the informational
    /// build, when that still holds.
    pub(in super::super) fn information(
        &self,
        family: &FusedCluster,
        fingerprints: &[Fingerprint],
    ) -> Option<bool> {
        self.carried.as_ref()?.information(family, fingerprints)
    }

    /// Records which of `families` the informational split skipped: every
    /// one absent from `eligible`.
    pub(in super::super) fn information_split(
        &mut self,
        families: &[FusedCluster],
        eligible: &[FusedCluster],
    ) {
        let Some(record) = self.record.as_mut() else {
            return;
        };
        let kept: HashSet<&Vec<usize>> = eligible.iter().map(|family| &family.members).collect();
        record.skipped = families
            .iter()
            .filter(|family| !kept.contains(&family.members))
            .map(|family| family.members.clone())
            .collect();
    }
}

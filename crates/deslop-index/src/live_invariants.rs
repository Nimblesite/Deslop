//! Incremental LSH band re-starring and consecutive `didChange` coalescing
//! ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS], [LSP-TRANSPORT-DISPATCH]).

/// Strategy for incrementally re-starring one dirty sorted LSH band bucket
/// ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandRestarAction {
    /// Bucket has fewer than two members; emits zero pairs.
    Empty,
    /// Smallest member `centre` is unchanged: every unchanged-to-unchanged star
    /// edge `(centre, u)` was already emitted by this band before the edit, so
    /// only `(centre, c)` for changed `c` needs to be set.
    UnchangedCentre(usize),
    /// Smallest member is changed: the star centre moved, so unchanged members'
    /// old star must be cleared before setting the full bucket's star.
    FullRestar,
}

/// Classifies a sorted band bucket `group` into the exact minimal re-star action.
///
/// `retired_before_centre` must be `true` whenever a record that left this
/// bucket during the edit could have preceded `group[0]` in the previous
/// corpus layout (in which case `group[0]` was not the old star centre).
#[must_use]
pub fn classify_band_restar(
    group: &[usize],
    is_changed: impl Fn(usize) -> bool,
    retired_before_centre: bool,
) -> BandRestarAction {
    let Some(&centre) = group.first() else {
        return BandRestarAction::Empty;
    };
    if group.len() < 2 {
        return BandRestarAction::Empty;
    }
    if retired_before_centre || is_changed(centre) {
        BandRestarAction::FullRestar
    } else {
        BandRestarAction::UnchangedCentre(centre)
    }
}

/// First index of the minimal equivalent suffix of `edits`: the index of the
/// last whole-document replacement (discarding all superseded prior edits),
/// or `0` when no edit replaces the whole document ([LSP-TRANSPORT-DISPATCH]).
#[must_use]
pub fn active_edit_start<T>(edits: &[T], is_full_replace: impl Fn(&T) -> bool) -> usize {
    edits.iter().rposition(is_full_replace).unwrap_or(0)
}

/// Outcome of coalescing consecutive queued `textDocument/didChange` payloads
/// for the same document URI ([LSP-TRANSPORT-DISPATCH]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoalescedEdits<T> {
    /// Latest editor document version in the coalesced burst.
    pub version: i32,
    /// Ordered minimal edit sequence equivalent to applying every notification in turn.
    pub changes: Vec<T>,
    /// Total queued notifications absorbed into this single pass.
    pub absorbed: usize,
}

/// Folds consecutive queued `(version, changes)` notifications for one document
/// into a single equivalent edit batch, dropping edits superseded by any
/// full-document replacement via [`active_edit_start`].
#[must_use]
pub fn coalesce_same_doc_changes<T>(
    first_version: i32,
    first_changes: Vec<T>,
    follow_ups: impl IntoIterator<Item = (i32, Vec<T>)>,
    is_full_replace: impl Fn(&T) -> bool,
) -> CoalescedEdits<T> {
    let mut version = first_version;
    let mut all = first_changes;
    let mut absorbed = 1_usize;
    for (next_version, next_changes) in follow_ups {
        version = next_version;
        absorbed = absorbed.saturating_add(1);
        all.extend(next_changes);
    }
    let start = active_edit_start(&all, is_full_replace);
    let changes = all.into_iter().skip(start).collect();
    CoalescedEdits {
        version,
        changes,
        absorbed,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        active_edit_start, classify_band_restar, coalesce_same_doc_changes, BandRestarAction,
    };

    #[test]
    fn classify_band_restar_selects_unchanged_centre_when_smallest_is_unchanged() {
        assert_eq!(
            classify_band_restar(&[], |_| false, false),
            BandRestarAction::Empty
        );
        assert_eq!(
            classify_band_restar(&[2], |_| false, false),
            BandRestarAction::Empty
        );
        assert_eq!(
            classify_band_restar(&[2, 5, 9], |id| id == 5, false),
            BandRestarAction::UnchangedCentre(2)
        );
        assert_eq!(
            classify_band_restar(&[2, 5, 9], |id| id == 5, true),
            BandRestarAction::FullRestar
        );
        assert_eq!(
            classify_band_restar(&[2, 5, 9], |id| id == 2, false),
            BandRestarAction::FullRestar
        );
    }

    #[test]
    fn coalesce_drops_edits_superseded_by_full_replacement() {
        assert_eq!(active_edit_start(&[false, true, false], |b| *b), 1);
        assert_eq!(active_edit_start(&[false, false], |b| *b), 0);
        let merged = coalesce_same_doc_changes(
            2,
            vec![(false, "a"), (false, "b")],
            vec![(3, vec![(true, "whole")]), (4, vec![(false, "c")])],
            |(full, _)| *full,
        );
        assert_eq!(merged.version, 4);
        assert_eq!(merged.absorbed, 3);
        assert_eq!(merged.changes, vec![(true, "whole"), (false, "c")]);
    }
}

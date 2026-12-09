//! Formally verified kernels for incremental LSH band re-starring and
//! consecutive `didChange` coalescing ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS],
//! [LSP-TRANSPORT-DISPATCH]).
//!
//! Kept in `deslop-index` with zero heap-allocating inner kernels so
//! `cargo kani -p deslop-index` exhaustively model-checks the exact production
//! functions within low RSS caps.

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

#[cfg(kani)]
mod kani_proofs {
    use super::{active_edit_start, classify_band_restar, BandRestarAction};

    /// Compact pair slot in a 5-element universe (`0 <= i < j < 5` -> `0..10`).
    fn pair_slot(left: usize, right: usize) -> usize {
        let (a, b) = if left < right {
            (left, right)
        } else {
            (right, left)
        };
        match (a, b) {
            (0, 1) => 0,
            (0, 2) => 1,
            (0, 3) => 2,
            (0, 4) => 3,
            (1, 2) => 4,
            (1, 3) => 5,
            (1, 4) => 6,
            (2, 3) => 7,
            (2, 4) => 8,
            _ => 9,
        }
    }

    /// [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] Over every before/after membership
    /// of a 5-element sorted band bucket (including retired old centres that left
    /// the bucket), every changed-member mask, every pure `admit` matrix, and
    /// every pre-existing source bitmask, the `classify_band_restar` fast path
    /// produces bit-for-bit identical pair masks to full `clear(unchanged)` +
    /// `set(group)`.
    #[kani::proof]
    #[kani::unwind(11)]
    fn unchanged_centre_restar_matches_full_clear_and_set() {
        const BAND_BIT: u8 = 0b01;
        const OTHER_BIT: u8 = 0b10;

        let before_mask: u8 = kani::any();
        let after_mask: u8 = kani::any();
        let changed_mask: u8 = kani::any();
        let admitted_mask: u16 = kani::any();
        let other_sources_mask: u16 = kani::any();
        kani::assume(before_mask < 32 && after_mask < 32 && changed_mask < 32);
        kani::assume((before_mask & !changed_mask) == (after_mask & !changed_mask));

        let mut before_buf = [0_usize; 5];
        let mut before_len = 0_usize;
        let mut group_buf = [0_usize; 5];
        let mut group_len = 0_usize;
        let mut unch_buf = [0_usize; 5];
        let mut unch_len = 0_usize;
        for idx in 0_usize..5 {
            let bit = 1_u8 << idx;
            if (before_mask & bit) != 0 {
                before_buf[before_len] = idx;
                before_len += 1;
            }
            if (after_mask & bit) != 0 {
                group_buf[group_len] = idx;
                group_len += 1;
                if (changed_mask & bit) == 0 {
                    unch_buf[unch_len] = idx;
                    unch_len += 1;
                }
            }
        }
        let before = &before_buf[..before_len];
        let group = &group_buf[..group_len];
        let unchanged = &unch_buf[..unch_len];

        let mut initial = [0_u8; 10];
        for i in 0_usize..5 {
            for j in (i + 1)..5 {
                let slot = pair_slot(i, j);
                let both_unchanged =
                    (changed_mask & (1_u8 << i)) == 0 && (changed_mask & (1_u8 << j)) == 0;
                if both_unchanged
                    && (admitted_mask & (1_u16 << slot)) != 0
                    && (other_sources_mask & (1_u16 << slot)) != 0
                {
                    initial[slot] |= OTHER_BIT;
                }
            }
        }
        if let Some(&b0) = before.first() {
            if (changed_mask & (1_u8 << b0)) == 0 {
                for &b in before.iter().skip(1) {
                    if (changed_mask & (1_u8 << b)) == 0 {
                        let slot = pair_slot(b0, b);
                        if (admitted_mask & (1_u16 << slot)) != 0 {
                            initial[slot] |= BAND_BIT;
                        }
                    }
                }
            }
        }

        let mut reference = initial;
        if let Some(&u0) = unchanged.first() {
            for &u in unchanged.iter().skip(1) {
                reference[pair_slot(u0, u)] &= !BAND_BIT;
            }
        }
        if let Some(&g0) = group.first() {
            for &g in group.iter().skip(1) {
                let slot = pair_slot(g0, g);
                if (admitted_mask & (1_u16 << slot)) != 0 {
                    reference[slot] |= BAND_BIT;
                }
            }
        }

        let is_changed = |idx: usize| (changed_mask & (1_u8 << idx)) != 0;
        let retired_mask = before_mask & !after_mask;
        let retired_before_centre = group.first().is_some_and(|&centre| {
            let mut found = false;
            for idx in 0_usize..5 {
                if idx < centre && (retired_mask & (1_u8 << idx)) != 0 {
                    found = true;
                }
            }
            found
        });

        let mut candidate = initial;
        match classify_band_restar(group, is_changed, retired_before_centre) {
            BandRestarAction::Empty => {}
            BandRestarAction::UnchangedCentre(centre) => {
                for &other in group.iter().skip(1) {
                    if is_changed(other) {
                        let slot = pair_slot(centre, other);
                        if (admitted_mask & (1_u16 << slot)) != 0 {
                            candidate[slot] |= BAND_BIT;
                        }
                    }
                }
            }
            BandRestarAction::FullRestar => {
                if let Some(&u0) = unchanged.first() {
                    for &u in unchanged.iter().skip(1) {
                        candidate[pair_slot(u0, u)] &= !BAND_BIT;
                    }
                }
                if let Some(&g0) = group.first() {
                    for &g in group.iter().skip(1) {
                        let slot = pair_slot(g0, g);
                        if (admitted_mask & (1_u16 << slot)) != 0 {
                            candidate[slot] |= BAND_BIT;
                        }
                    }
                }
            }
        }

        assert_eq!(candidate, reference);
    }

    /// Symbolic edit over a 2-slot document buffer for coalescing equivalence.
    #[derive(Clone, Copy)]
    enum SymEdit {
        Full(u8, u8),
        Patch(bool, u8),
    }

    impl SymEdit {
        fn any() -> Self {
            if kani::any() {
                Self::Full(kani::any(), kani::any())
            } else {
                Self::Patch(kani::any(), kani::any())
            }
        }

        fn is_full(&self) -> bool {
            matches!(self, Self::Full(..))
        }

        fn apply(self, buf: &mut [u8; 2]) {
            match self {
                Self::Full(a, b) => {
                    buf[0] = a;
                    buf[1] = b;
                }
                Self::Patch(second, val) => {
                    buf[usize::from(second)] = val;
                }
            }
        }
    }

    /// [LSP-TRANSPORT-DISPATCH] For every sequence of up to 5 full-replace or
    /// incremental edits on a document buffer, applying only `&edits[active_edit_start..]`
    /// yields the exact same final document buffer as applying all edits in order.
    #[kani::proof]
    #[kani::unwind(7)]
    fn active_edit_start_preserves_final_document_state() {
        let init = [kani::any::<u8>(), kani::any::<u8>()];
        let edits = [
            SymEdit::any(),
            SymEdit::any(),
            SymEdit::any(),
            SymEdit::any(),
            SymEdit::any(),
        ];
        let len: usize = kani::any();
        kani::assume(len <= 5);
        let slice = &edits[..len];

        let mut seq_buf = init;
        for edit in slice {
            edit.apply(&mut seq_buf);
        }

        let start = active_edit_start(slice, SymEdit::is_full);
        assert!(start <= len);
        let mut coal_buf = init;
        for edit in &slice[start..] {
            edit.apply(&mut coal_buf);
        }

        assert_eq!(coal_buf, seq_buf);
    }
}

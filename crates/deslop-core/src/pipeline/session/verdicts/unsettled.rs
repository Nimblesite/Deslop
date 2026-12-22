//! [PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS] Per-file unsettled byte-range
//! intervals used to decide whether a carried verdict can be reused across an edit.

use std::collections::{HashMap, HashSet};

use crate::{ast::ByteRange, fingerprint::Fingerprint, state::FileId};

/// Records whose measurements an edit may have changed, per file, with
/// the files the edit changed.
pub(super) struct Unsettled {
    /// Files whose records were replaced, added or removed.
    changed: HashSet<FileId>,
    /// Ranges of unsettled records per file, by start, with the furthest
    /// end reached so far.
    reach: HashMap<FileId, Vec<(usize, usize)>>,
}

impl Unsettled {
    /// The unsettled set of `records` in `changed` files' corpus.
    pub(super) fn new<'a>(
        changed: HashSet<FileId>,
        records: impl Iterator<Item = &'a Fingerprint>,
    ) -> Self {
        let mut ranges: HashMap<FileId, Vec<ByteRange>> = HashMap::new();
        for record in records {
            ranges
                .entry(record.file_id)
                .or_default()
                .push(record.byte_range);
        }
        let reach = ranges
            .into_iter()
            .map(|(file, ranges)| (file, reach_of(ranges)))
            .collect();
        Self { changed, reach }
    }

    /// Whether `record`'s file is unchanged and no unsettled record of
    /// it touches `record`'s range.
    pub(super) fn settles(&self, record: &Fingerprint) -> bool {
        if self.changed.contains(&record.file_id) {
            return false;
        }
        let Some(reach) = self.reach.get(&record.file_id) else {
            return true;
        };
        let range = record.byte_range;
        let before_end = reach.partition_point(|(start, _)| *start <= range.end);
        before_end
            .checked_sub(1)
            .and_then(|last| reach.get(last))
            .is_none_or(|(_, furthest)| *furthest < range.start)
    }
}

/// `ranges` by start, each with the furthest end reached up to it.
fn reach_of(mut ranges: Vec<ByteRange>) -> Vec<(usize, usize)> {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut furthest = 0_usize;
    ranges
        .iter()
        .map(|range| {
            furthest = furthest.max(range.end);
            (range.start, furthest)
        })
        .collect()
}

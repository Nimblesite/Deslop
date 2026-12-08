//! Carried verdict ledger and layout remapping across live edits
//! ([PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS]).

use std::collections::{HashMap, HashSet};

use crate::{cluster::Folded, pair::CandidatePair, state::FileId};

/// Whether each `(file, start, end)` range is a run of whole authored
/// functions.
pub(in crate::pipeline::session) type FunctionRuns = HashMap<(FileId, usize, usize), bool>;

/// One pair's rescue outcome: overlap and verified async core.
pub(super) type RescueRow = (usize, usize, f64, bool);
/// One pair's content-gate verdict.
pub(super) type GateRow = (usize, usize, bool);

/// Per-pair measurements one render made, in that render's layout.
#[derive(Debug, Default)]
pub(in crate::pipeline::session) struct Verdicts {
    /// Rescue outcome of every candidate pair, sorted.
    pub(super) rescue: Vec<RescueRow>,
    /// Gate verdict of every pair the gate judged, sorted.
    pub(super) gate: Vec<GateRow>,
    /// Pairs copy recovery added, sorted.
    pub(super) recovered: Vec<(usize, usize)>,
    /// Every fused cluster's fold, by side and members.
    pub(super) folds: HashMap<(bool, Vec<usize>), Folded>,
    /// Each incomplete shape family's recovered pairs, by members.
    pub(super) recovery: HashMap<Vec<usize>, Vec<CandidatePair>>,
    /// Shape families the informational split skipped, by members.
    pub(super) skipped: HashSet<Vec<usize>>,
    /// Function-run answers read off each file's tree.
    pub(super) function_runs: FunctionRuns,
}

impl Verdicts {
    /// These verdicts re-indexed by `remap`, dropping every row with an
    /// endpoint `remap` rejects.
    pub(in crate::pipeline::session) fn remapped(
        self,
        remap: &dyn Fn(usize) -> Option<usize>,
    ) -> Self {
        let mut carried = Self {
            rescue: remap_rows(self.rescue, remap, |row| (&mut row.0, &mut row.1)),
            gate: remap_rows(self.gate, remap, |row| (&mut row.0, &mut row.1)),
            recovered: remap_rows(self.recovered, remap, |row| (&mut row.0, &mut row.1)),
            folds: self
                .folds
                .into_iter()
                .filter_map(|(key, folded)| remap_fold(key, folded, remap))
                .collect(),
            recovery: self
                .recovery
                .into_iter()
                .filter_map(|(members, pairs)| remap_recovery(members, pairs, remap))
                .collect(),
            skipped: self
                .skipped
                .into_iter()
                .filter_map(|members| members.into_iter().map(remap).collect())
                .collect(),
            function_runs: self.function_runs,
        };
        carried.sort();
        carried
    }

    /// Puts every row in key order.
    pub(super) fn sort(&mut self) {
        self.rescue.sort_unstable_by_key(|row| (row.0, row.1));
        self.gate.sort_unstable_by_key(|row| (row.0, row.1));
        self.recovered.sort_unstable();
    }
}

/// `rows` re-indexed by `remap`, dropping each row with an endpoint it rejects.
fn remap_rows<T>(
    rows: Vec<T>,
    remap: &dyn Fn(usize) -> Option<usize>,
    ends: impl Fn(&mut T) -> (&mut usize, &mut usize),
) -> Vec<T> {
    // The collect reuses `rows`' buffer in place, so shrink it or a
    // burst's peak capacity stays held for good ([LIVE-SCHEDULER-HEAP-STEADY]).
    let mut kept: Vec<T> = rows
        .into_iter()
        .filter_map(|mut row| {
            let (left, right) = ends(&mut row);
            *left = remap(*left)?;
            *right = remap(*right)?;
            Some(row)
        })
        .collect();
    kept.shrink_to_fit();
    kept
}

/// One fold re-indexed by `remap`, or `None` when any index is rejected.
fn remap_fold(
    (clones, members): (bool, Vec<usize>),
    folded: Folded,
    remap: &dyn Fn(usize) -> Option<usize>,
) -> Option<((bool, Vec<usize>), Folded)> {
    let members = members
        .into_iter()
        .map(remap)
        .collect::<Option<Vec<usize>>>()?;
    let folded = folded
        .into_iter()
        .map(|(group, kind)| {
            Some((
                group
                    .into_iter()
                    .map(remap)
                    .collect::<Option<Vec<usize>>>()?,
                kind,
            ))
        })
        .collect::<Option<Folded>>()?;
    Some(((clones, members), folded))
}

/// One family's recovered pairs re-indexed by `remap`, or `None` when any
/// index is rejected.
fn remap_recovery(
    members: Vec<usize>,
    pairs: Vec<CandidatePair>,
    remap: &dyn Fn(usize) -> Option<usize>,
) -> Option<(Vec<usize>, Vec<CandidatePair>)> {
    let members = members
        .into_iter()
        .map(remap)
        .collect::<Option<Vec<usize>>>()?;
    let pairs = pairs
        .into_iter()
        .map(|mut pair| {
            pair.left = remap(pair.left)?;
            pair.right = remap(pair.right)?;
            Some(pair)
        })
        .collect::<Option<Vec<CandidatePair>>>()?;
    Some((members, pairs))
}

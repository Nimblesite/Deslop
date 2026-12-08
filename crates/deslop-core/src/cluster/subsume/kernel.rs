//! [PIPELINE-CLUSTER-SUBSUME-KERNEL] Survivor selection inside one file
//! set.
//!
//! The views over one file set, in rank order, and the same-region
//! preference between every pair that has one, form a directed graph: an
//! edge runs from the view the survivor order prefers to the view it
//! re-describes. The published set is that graph's kernel — no published
//! view is beaten by another published view, and every unpublished view
//! is beaten by a published one. It is found by publishing, in rank
//! order, whichever undecided view no undecided or published view beats,
//! and absorbing the rest of its region as it goes. Publication is a
//! property of the views that end up published, not of the order they
//! were met in, so a view whose absorber leaves the set is judged again
//! against what remains: the release rule of [PIPELINE-CLUSTER-SUBSUME]
//! with nothing forgotten, and no rescan to forget it in.
//!
//! When every undecided view is beaten by another undecided view, the
//! survivor order has a cycle — enclosure decides one pair, and the
//! coverage-mass-id order decides the others the opposite way — and no
//! kernel exists. [PIPELINE-CLUSTER-SUBSUME-CYCLE] publishes the
//! undecided view that leads on the coverage-mass-id order and absorbs
//! the rest of its region.
//!
//! Straddles ([PIPELINE-CLUSTER-SUBSUME-STRADDLE]) are looked for among
//! the published views, removed for good, and the kernel is found again
//! without them.

use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap},
};

use super::{
    log_subsumption,
    straddle::{remove_straddlers, straddling_pairs},
    survivor::{outranks, same_region_survivor_prepared, Preference, PreparedView},
    tally::SubsumeTally,
    Cluster,
};
use crate::state::FileId;

/// The views over one file set, in rank order, with the same-region
/// preference between every pair that has one.
pub(super) struct Region<'a> {
    /// Views in rank order.
    views: Vec<&'a Cluster>,
    /// Source bytes that prove a straddled union was copied whole.
    sources: &'a HashMap<FileId, Vec<u8>>,
    /// Whether each view names every file once, so geometric straddles
    /// have an unambiguous occurrence pairing.
    unique_files: Vec<bool>,
    /// Per-view `(min_start, max_end)` in the file set's shared anchor file,
    /// reused by both initial edge sweep and straddle-pair sweep.
    anchor_spans: Option<Vec<(usize, usize)>>,
    /// `beaters[view]`: views that re-describe `view` and outrank it.
    beaters: Vec<Vec<usize>>,
    /// `beaten[view]`: views that `view` re-describes and outranks.
    beaten: Vec<Vec<usize>>,
}

impl<'a> Region<'a> {
    /// Evaluates every potentially overlapping pair of `views` via a 1D
    /// interval sweep over the file set's anchor file, pruning pairs whose
    /// anchor-file spans cannot touch ([PIPELINE-CLUSTER-SUBSUME], #700/#616).
    pub(super) fn new(
        views: Vec<&'a Cluster>,
        tally: &mut SubsumeTally,
        sources: &'a HashMap<FileId, Vec<u8>>,
    ) -> Self {
        let prepared: Vec<PreparedView<'a>> =
            views.iter().map(|view| PreparedView::new(view)).collect();
        let unique_files = prepared.iter().map(|view| view.unique_files).collect();
        let count = views.len();
        let spans = anchor_sweep_spans(&prepared);
        let anchor_spans = spans.as_ref().map(|sorted| {
            let mut by_view = vec![(0_usize, 0_usize); count];
            for &(start, end, idx) in sorted {
                if let Some(slot) = by_view.get_mut(idx) {
                    *slot = (start, end);
                }
            }
            by_view
        });
        let mut region = Self {
            views,
            sources,
            unique_files,
            anchor_spans,
            beaters: vec![Vec::new(); count],
            beaten: vec![Vec::new(); count],
        };
        if let Some(spans) = spans {
            region.connect_sweep(&spans, &prepared, tally);
        } else {
            region.connect_all(&prepared, tally);
        }
        region.sort_edges();
        region
    }

    /// Reference `O(N^2)` construction for differential parity tests.
    #[cfg(test)]
    pub(super) fn new_brute_force_for_test(
        views: Vec<&'a Cluster>,
        tally: &mut SubsumeTally,
        sources: &'a HashMap<FileId, Vec<u8>>,
    ) -> Self {
        let count = views.len();
        let unique_files = views
            .iter()
            .map(|view| super::survivor::PreparedView::new(view).unique_files)
            .collect();
        let mut region = Self {
            views,
            sources,
            unique_files,
            anchor_spans: None,
            beaters: vec![Vec::new(); count],
            beaten: vec![Vec::new(); count],
        };
        for first in 0..count {
            for second in first.saturating_add(1)..count {
                if let Some((left, right)) = region.pair(first, second) {
                    let pref = super::survivor::same_region_survivor(left, right);
                    tally.evaluated(pref);
                    region.record_preference(first, second, pref);
                }
            }
        }
        region
    }

    /// Sweep-line over `spans` sorted by `(min_start, max_end, index)`.
    fn connect_sweep(
        &mut self,
        spans: &[(usize, usize, usize)],
        prepared: &[PreparedView<'a>],
        tally: &mut SubsumeTally,
    ) {
        for (pos, &(_, left_end, left_idx)) in spans.iter().enumerate() {
            for &(right_start, _, right_idx) in
                spans.get(pos.saturating_add(1)..).unwrap_or_default()
            {
                if right_start > left_end {
                    break;
                }
                let (first, second) = if left_idx < right_idx {
                    (left_idx, right_idx)
                } else {
                    (right_idx, left_idx)
                };
                self.connect_prepared(first, second, prepared, tally);
            }
        }
    }

    /// Fallback all-pairs connection when views do not share a common anchor file.
    fn connect_all(&mut self, prepared: &[PreparedView<'a>], tally: &mut SubsumeTally) {
        for first in 0..prepared.len() {
            for second in first.saturating_add(1)..prepared.len() {
                self.connect_prepared(first, second, prepared, tally);
            }
        }
    }

    /// Records the survivor of `first` and `second` from pre-sorted views.
    fn connect_prepared(
        &mut self,
        first: usize,
        second: usize,
        prepared: &[PreparedView<'a>],
        tally: &mut SubsumeTally,
    ) {
        let Some((left, right)) = prepared.get(first).zip(prepared.get(second)) else {
            return;
        };
        let preference = same_region_survivor_prepared(left, right);
        tally.evaluated(preference);
        self.record_preference(first, second, preference);
    }

    /// Inserts the directed edge implied by `preference`.
    fn record_preference(&mut self, first: usize, second: usize, preference: Preference) {
        match preference {
            Preference::First => self.edge(first, second),
            Preference::Second => self.edge(second, first),
            Preference::Neither => {}
        }
    }

    /// Keeps adjacency lists in deterministic index order after sweep insertion.
    fn sort_edges(&mut self) {
        for list in &mut self.beaters {
            list.sort_unstable();
        }
        for list in &mut self.beaten {
            list.sort_unstable();
        }
    }

    /// Records that `winner` re-describes and outranks `loser`.
    fn edge(&mut self, winner: usize, loser: usize) {
        if let Some(list) = self.beaters.get_mut(loser) {
            list.push(winner);
        }
        if let Some(list) = self.beaten.get_mut(winner) {
            list.push(loser);
        }
    }

    /// How many views the region holds.
    fn len(&self) -> usize {
        self.views.len()
    }

    /// The views that re-describe `view` and outrank it.
    fn beaters(&self, view: usize) -> &[usize] {
        self.beaters.get(view).map_or(&[], Vec::as_slice)
    }

    /// The views that `view` re-describes and outranks.
    fn beaten(&self, view: usize) -> &[usize] {
        self.beaten.get(view).map_or(&[], Vec::as_slice)
    }

    /// Both clusters, when both positions exist.
    pub(super) fn pair(&self, first: usize, second: usize) -> Option<(&'a Cluster, &'a Cluster)> {
        Some((*self.views.get(first)?, *self.views.get(second)?))
    }

    /// Whether each occurrence of this view has a distinct file identity.
    pub(super) fn unambiguous(&self, view: usize) -> bool {
        self.unique_files.get(view).copied().unwrap_or(false)
    }

    /// Ranked views in this file-set region.
    pub(super) fn views(&self) -> &[&'a Cluster] {
        &self.views
    }

    /// Corpus source bytes for copied-union straddle checks.
    pub(super) const fn sources(&self) -> &'a HashMap<FileId, Vec<u8>> {
        self.sources
    }

    /// Per-view anchor-file `(min_start, max_end)` bounds when all views share one.
    pub(super) fn anchor_spans(&self) -> Option<&[(usize, usize)]> {
        self.anchor_spans.as_deref()
    }
}

/// Bounding spans in the shared anchor file sorted by `(start, end, index)`,
/// or `None` when the views do not share a common anchor file.
fn anchor_sweep_spans(prepared: &[PreparedView<'_>]) -> Option<Vec<(usize, usize, usize)>> {
    let anchor = prepared.first()?.sorted.first()?.file_id;
    let mut spans = Vec::with_capacity(prepared.len());
    for (idx, view) in prepared.iter().enumerate() {
        let (start, end) = view.file_span(anchor)?;
        spans.push((start, end, idx));
    }
    spans.sort_unstable();
    Some(spans)
}

/// Resolves one region: the positions of its published views, in rank
/// order.
pub(super) fn resolve(region: &Region<'_>, tally: &mut SubsumeTally) -> Vec<usize> {
    let mut straddled = vec![false; region.len()];
    loop {
        let published = kernel(region, &straddled, tally);
        let pairs = straddling_pairs(region, &published);
        if pairs.is_empty() {
            return published;
        }
        tally.straddle_round(pairs.len());
        for (first, second, verdict) in pairs {
            remove_straddlers(region, &mut straddled, first, second, verdict);
        }
    }
}

/// Publication state of one view while its region is resolved.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Not yet judged against the published set.
    Undecided,
    /// A finding.
    Published,
    /// Re-described and outranked by a published view.
    Absorbed,
    /// Removed as a straddler in an earlier round.
    Straddled,
}

/// Live bookkeeping for one kernel computation over a region.
struct Resolution<'r, 'a> {
    /// The region being resolved.
    region: &'r Region<'a>,
    /// Each view's state.
    states: Vec<State>,
    /// How many undecided or published views still beat each view.
    live_beaters: Vec<usize>,
    /// Undecided views nothing live beats, in rank order.
    ready: BTreeSet<usize>,
}

/// The kernel of the region with `straddled` views removed: published
/// positions in rank order.
fn kernel(region: &Region<'_>, straddled: &[bool], tally: &mut SubsumeTally) -> Vec<usize> {
    let mut resolution = Resolution::new(region, straddled);
    let mut published = Vec::new();
    while let Some(next) = resolution
        .next_source()
        .or_else(|| resolution.break_cycle(tally))
    {
        resolution.publish(next, tally);
        published.push(next);
    }
    published.sort_unstable();
    published
}

impl<'r, 'a> Resolution<'r, 'a> {
    /// Every view undecided except the straddlers, with its live-beater
    /// count and the initial ready set.
    fn new(region: &'r Region<'a>, straddled: &[bool]) -> Self {
        let gone = |view: usize| straddled.get(view).copied().unwrap_or(true);
        let states: Vec<State> = (0..region.len())
            .map(|view| {
                if gone(view) {
                    State::Straddled
                } else {
                    State::Undecided
                }
            })
            .collect();
        let live_beaters: Vec<usize> = (0..region.len())
            .map(|view| {
                region
                    .beaters(view)
                    .iter()
                    .filter(|beater| !gone(**beater))
                    .count()
            })
            .collect();
        let ready = states
            .iter()
            .zip(&live_beaters)
            .enumerate()
            .filter(|(_, (state, live))| **state == State::Undecided && **live == 0)
            .map(|(view, _)| view)
            .collect();
        Self {
            region,
            states,
            live_beaters,
            ready,
        }
    }

    /// The best-ranked undecided view nothing live beats.
    fn next_source(&mut self) -> Option<usize> {
        self.ready.pop_first()
    }

    /// [PIPELINE-CLUSTER-SUBSUME-CYCLE] With every undecided view beaten
    /// by another, the view that leads on occurrence coverage, mass and
    /// id is the finding.
    fn break_cycle(&self, tally: &mut SubsumeTally) -> Option<usize> {
        let best = (0..self.region.len())
            .filter(|view| self.state(*view) == State::Undecided)
            .max_by(|left, right| {
                self.region
                    .pair(*left, *right)
                    .map_or(Ordering::Equal, |(first, second)| outranks(first, second))
            })?;
        tally.cycle_broken();
        Some(best)
    }

    /// Publishes `view` and absorbs every undecided view of its region.
    fn publish(&mut self, view: usize, tally: &mut SubsumeTally) {
        self.set(view, State::Published);
        let region = self.region;
        let rivals = region.beaten(view).iter().chain(region.beaters(view));
        for rival in rivals {
            if self.state(*rival) == State::Undecided {
                self.absorb(*rival, view, tally);
            }
        }
    }

    /// Absorbs `rival` into `survivor`, freeing the views `rival` beat.
    fn absorb(&mut self, rival: usize, survivor: usize, tally: &mut SubsumeTally) {
        self.set(rival, State::Absorbed);
        tally.absorbed();
        let _ = self.ready.remove(&rival);
        let region = self.region;
        if let Some((winner, loser)) = region.pair(survivor, rival) {
            log_subsumption(winner, loser, "absorbed");
        }
        for freed in region.beaten(rival) {
            self.release_beater(*freed);
        }
    }

    /// One fewer live view beats `view`; with none left it is ready.
    fn release_beater(&mut self, view: usize) {
        let Some(count) = self.live_beaters.get_mut(view) else {
            return;
        };
        *count = count.saturating_sub(1);
        if *count == 0 && self.state(view) == State::Undecided {
            let _ = self.ready.insert(view);
        }
    }

    /// The state of `view`; positions outside the region count as gone.
    fn state(&self, view: usize) -> State {
        self.states.get(view).copied().unwrap_or(State::Straddled)
    }

    /// Sets the state of `view` when the position exists.
    fn set(&mut self, view: usize, state: State) {
        if let Some(slot) = self.states.get_mut(view) {
            *slot = state;
        }
    }
}

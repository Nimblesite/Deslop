//! [PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS] Per-pair measurements carried
//! across live edits.
//!
//! The shared-subtree rescue and the content gate judge one candidate
//! pair at a time. Each verdict reads the pair's two files and one
//! corpus-wide input: the exact clones that relate to its endpoints, by
//! containment ([`crate::pair::ExactClones`]). An exact clone between two
//! unchanged files appears or vanishes only when a pair incident to one of
//! its records does, and that happens only to a record of a group the
//! edit re-paired ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS]) or to an
//! endpoint of a copy-recovery pair that came or went. So a pair whose
//! files did not change and whose endpoints overlap none of those records
//! keeps its previous verdicts; every other pair is measured again.

use std::{
    collections::{HashMap, HashSet},
    hash::RandomState,
};

use super::PipelineSession;
use crate::{
    ast::ByteRange,
    cluster::Folded,
    cluster_filters::ParseCache,
    fingerprint::Fingerprint,
    overlap::{apply_shared_subtree_rescue_in, RescueContext},
    pair::{
        apply_pair_content_gate, fingerprints_at, CandidatePair, CarriedRecoveryGroup,
        FusedCluster, RecordedHashGroup, Recovery, RecoveryCache, MAX_SESSION_INDEX_BYTES,
    },
    state::FileId,
};

mod ledger;
pub(super) use ledger::{FunctionRuns, Verdicts};

/// Records whose measurements an edit may have changed, per file, with
/// the files the edit changed.
struct Unsettled {
    /// Files whose records were replaced, added or removed.
    changed: HashSet<FileId>,
    /// Ranges of unsettled records per file, by start, with the furthest
    /// end reached so far.
    reach: HashMap<FileId, Vec<(usize, usize)>>,
}

impl Unsettled {
    /// The unsettled set of `records` in `changed` files' corpus.
    fn new<'a>(changed: HashSet<FileId>, records: impl Iterator<Item = &'a Fingerprint>) -> Self {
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
    fn settles(&self, record: &Fingerprint) -> bool {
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

/// What the previous render measured, carried into this one.
pub(super) struct CarriedVerdicts {
    /// The previous verdicts, re-indexed into this corpus.
    verdicts: Verdicts,
    /// Records the rescue may not trust.
    rescue_unsettled: Unsettled,
    /// Records the gate may not trust, once recovery has run.
    gate_unsettled: Option<Unsettled>,
    /// The changed files and the records the edit re-paired.
    changed: HashSet<FileId>,
    /// Indices of the records the edit re-paired.
    re_paired: Vec<usize>,
}

impl CarriedVerdicts {
    /// Carries `verdicts` into a corpus whose `changed` files changed and
    /// whose `re_paired` records were re-paired.
    pub(super) fn new(
        verdicts: Verdicts,
        changed: HashSet<FileId>,
        re_paired: Vec<usize>,
        fingerprints: &[Fingerprint],
    ) -> Self {
        let mut verdicts = verdicts;
        verdicts
            .function_runs
            .retain(|(file, ..), _| !changed.contains(file));
        let records = fingerprints_at(&re_paired, fingerprints);
        Self {
            verdicts,
            rescue_unsettled: Unsettled::new(changed.clone(), records),
            gate_unsettled: None,
            changed,
            re_paired,
        }
    }

    /// Whether every fingerprint at `indices` is settled under `unsettled`.
    fn all_settled(
        unsettled: &Unsettled,
        indices: impl IntoIterator<Item = usize>,
        fingerprints: &[Fingerprint],
    ) -> bool {
        indices.into_iter().all(|index| {
            fingerprints
                .get(index)
                .is_some_and(|record| unsettled.settles(record))
        })
    }

    /// The previous rescue outcome of `pair`, when it still holds.
    fn rescue(&self, pair: &CandidatePair, fingerprints: &[Fingerprint]) -> Option<(f64, bool)> {
        if !Self::all_settled(
            &self.rescue_unsettled,
            [pair.left, pair.right],
            fingerprints,
        ) {
            return None;
        }
        stored_row(&self.verdicts.rescue, pair, |row| (row.0, row.1)).map(|row| (row.2, row.3))
    }

    /// The previous fold of `fused` on side `clones`, when every member
    /// is settled.
    fn fold(
        &self,
        clones: bool,
        fused: &FusedCluster,
        fingerprints: &[Fingerprint],
    ) -> Option<Folded> {
        let unsettled = self.gate_unsettled.as_ref()?;
        if !Self::all_settled(unsettled, fused.members.iter().copied(), fingerprints) {
            return None;
        }
        self.verdicts
            .folds
            .get(&(clones, fused.members.clone()))
            .cloned()
    }

    /// Takes the carried state for a hash group with `hash` matching `members`,
    /// preferring an exact member match and otherwise the carried group sharing
    /// the most surviving members with `members`.
    fn take_recovery_group(
        &mut self,
        hash: [u8; 32],
        members: &[usize],
    ) -> Option<CarriedRecoveryGroup> {
        let bucket = self.verdicts.recovery.get_mut(&hash)?;
        let pos = bucket
            .iter()
            .position(|group| !group.had_removals && group.members == members)
            .or_else(|| {
                bucket
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, group)| {
                        let shared = group
                            .members
                            .iter()
                            .filter(|member| members.binary_search(member).is_ok())
                            .count();
                        (shared > 0).then_some((idx, shared))
                    })
                    .max_by_key(|&(_, shared)| shared)
                    .map(|(idx, _)| idx)
            })?;
        let group = bucket.swap_remove(pos);
        if bucket.is_empty() {
            let _removed = self.verdicts.recovery.remove(&hash);
        }
        Some(group)
    }

    /// Whether fingerprint `index` is settled under the rescue's unsettled set.
    fn is_rescue_settled(&self, index: usize, fingerprints: &[Fingerprint]) -> bool {
        fingerprints
            .get(index)
            .is_some_and(|record| self.rescue_unsettled.settles(record))
    }

    /// The previous gate verdict of `pair`, when it still holds.
    fn gate(&self, pair: &CandidatePair, fingerprints: &[Fingerprint]) -> Option<bool> {
        let unsettled = self.gate_unsettled.as_ref()?;
        if !Self::all_settled(unsettled, [pair.left, pair.right], fingerprints) {
            return None;
        }
        stored_row(&self.verdicts.gate, pair, |row| (row.0, row.1)).map(|row| row.2)
    }

    /// Partitions `pairs` in place so pairs that must be measured sit in
    /// `pairs[..fresh]` and settled pairs carry their previous outcomes in
    /// `pairs[fresh..]` — zero auxiliary allocation ([LIVE-SCHEDULER-HEAP-PASS-PEAK]).
    fn partition_settled(
        &self,
        pairs: &mut [CandidatePair],
        fingerprints: &[Fingerprint],
    ) -> usize {
        let mut fresh = 0_usize;
        for index in 0..pairs.len() {
            let outcome = pairs
                .get(index)
                .and_then(|pair| self.rescue(pair, fingerprints));
            if let Some((overlap, verified)) = outcome {
                if let Some(pair) = pairs.get_mut(index) {
                    pair.shared_subtree_overlap = overlap;
                    pair.verified_async_core = verified;
                }
            } else {
                pairs.swap(fresh, index);
                fresh = fresh.saturating_add(1);
            }
        }
        fresh
    }

    /// Settles the gate's unsettled set once recovery has added
    /// `recovered`: unchanged-to-unchanged recovered pairs that came or
    /// went join the unsettled records.
    fn recovery_ran(&mut self, recovered: &[(usize, usize)], fingerprints: &[Fingerprint]) {
        let before: HashSet<&(usize, usize)> = self.verdicts.recovered.iter().collect();
        let now: HashSet<&(usize, usize)> = recovered.iter().collect();
        let is_unchanged = |index: usize| {
            fingerprints
                .get(index)
                .is_some_and(|record| !self.changed.contains(&record.file_id))
        };
        let moved = before
            .symmetric_difference(&now)
            .filter(|&&(left, right)| is_unchanged(*left) && is_unchanged(*right))
            .flat_map(|(left, right)| [*left, *right]);
        let records = self
            .re_paired
            .iter()
            .copied()
            .chain(moved)
            .filter_map(|index| fingerprints.get(index));
        self.gate_unsettled = Some(Unsettled::new(self.changed.clone(), records));
    }
}

/// The row stored for `pair`, keyed by `key` as its two fingerprint indices.
fn stored_row<'rows, R>(
    rows: &'rows [R],
    pair: &CandidatePair,
    key: impl FnMut(&R) -> (usize, usize),
) -> Option<&'rows R> {
    rows.binary_search_by_key(&(pair.left, pair.right), key)
        .ok()
        .and_then(|position| rows.get(position))
}

/// One render's verdict bookkeeping: what it may reuse, and what it
/// records for the next pass.
pub(super) struct VerdictPass {
    /// The previous render's verdicts, when this pass may reuse them.
    carried: Option<CarriedVerdicts>,
    /// This render's verdicts, when a ledger will keep them.
    record: Option<Verdicts>,
}

impl VerdictPass {
    /// A pass reusing `carried` and recording when `keeps` is set.
    pub(super) fn new(carried: Option<CarriedVerdicts>, keeps: bool) -> Self {
        Self {
            carried,
            record: keeps.then(Verdicts::default),
        }
    }

    /// Applies every still-valid rescue outcome to `pairs` and moves the
    /// pairs that must be measured to the front in place. Returns their count.
    pub(super) fn settle_rescue(
        &self,
        pairs: &mut [CandidatePair],
        fingerprints: &[Fingerprint],
    ) -> usize {
        self.carried.as_ref().map_or(pairs.len(), |carried| {
            carried.partition_settled(pairs, fingerprints)
        })
    }

    /// Records every pair's rescue outcome.
    pub(super) fn rescued(&mut self, pairs: &[CandidatePair]) {
        if let Some(record) = self.record.as_mut() {
            record.rescue = pairs
                .iter()
                .map(|pair| {
                    let outcome = (pair.shared_subtree_overlap, pair.verified_async_core);
                    (pair.left, pair.right, outcome.0, outcome.1)
                })
                .collect();
        }
    }

    /// Records the pairs copy recovery added and settles the gate's
    /// reuse against them.
    pub(super) fn recovered(&mut self, added: &[CandidatePair], fingerprints: &[Fingerprint]) {
        let keys: Vec<(usize, usize)> = added.iter().map(|pair| (pair.left, pair.right)).collect();
        if let Some(carried) = self.carried.as_mut() {
            carried.recovery_ran(&keys, fingerprints);
        }
        if let Some(record) = self.record.as_mut() {
            record.recovered = keys;
        }
    }

    /// The previous gate verdict of `pair`, when it still holds.
    pub(super) fn gate(&self, pair: &CandidatePair, fingerprints: &[Fingerprint]) -> Option<bool> {
        self.carried.as_ref()?.gate(pair, fingerprints)
    }

    /// [PIPELINE-INCREMENTAL-ANALYSIS-CLUSTERS] The previous fold of
    /// `fused` on side `clones`, when it still holds.
    pub(super) fn fold(
        &self,
        clones: bool,
        fused: &FusedCluster,
        fingerprints: &[Fingerprint],
    ) -> Option<Folded> {
        self.carried.as_ref()?.fold(clones, fused, fingerprints)
    }

    /// [PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY] Mutable recovery cache handle
    /// moving carried hash groups and compact indices into the recovery pass
    /// without cloning.
    pub(super) fn recovery_cache<'a>(
        &'a mut self,
        fingerprints: &'a [Fingerprint],
    ) -> PassRecoveryCache<'a> {
        PassRecoveryCache {
            pass: self,
            fingerprints,
        }
    }

    /// Records each incomplete hash group's recovered pairs and compact index,
    /// retaining compact indices only up to [`MAX_SESSION_INDEX_BYTES`] (largest
    /// groups first) so resting LSP memory stays strictly bounded
    /// ([LIVE-SCHEDULER-HEAP-STEADY]).
    pub(super) fn families_recovered(&mut self, recovery: Recovery) {
        let Some(record) = self.record.as_mut() else {
            return;
        };
        let mut groups = recovery.by_hash_group;
        enforce_index_budget(&mut groups, MAX_SESSION_INDEX_BYTES);
        for RecordedHashGroup {
            hash,
            mut members,
            mut pairs,
            index,
        } in groups
        {
            members.shrink_to_fit();
            pairs.shrink_to_fit();
            record
                .recovery
                .entry(hash)
                .or_default()
                .push(CarriedRecoveryGroup {
                    members,
                    had_removals: false,
                    pairs,
                    removed_incident: Vec::new(),
                    index,
                });
        }
    }

    /// Records the fold of every fused cluster on side `clones`.
    pub(super) fn folded(&mut self, clones: bool, fused: &[FusedCluster], folds: Vec<Folded>) {
        if let Some(record) = self.record.as_mut() {
            let rows = fused
                .iter()
                .zip(folds)
                .map(|(fused, folded)| ((clones, fused.members.clone()), folded));
            record.folds.extend(rows);
        }
    }

    /// Records the gate's verdict on every pair it was handed.
    fn judged(&mut self, admitted: &[CandidatePair]) {
        let Some(record) = self.record.as_mut() else {
            return;
        };
        let mut kept: Vec<(usize, usize)> = admitted
            .iter()
            .map(|pair| (pair.left, pair.right))
            .collect();
        kept.sort_unstable();
        for row in &mut record.gate {
            row.2 = kept.binary_search(&(row.0, row.1)).is_ok();
        }
    }

    /// Opens the gate record with every pair handed to the gate.
    fn handing(&mut self, pairs: &[CandidatePair]) {
        if let Some(record) = self.record.as_mut() {
            record.gate = pairs
                .iter()
                .map(|pair| (pair.left, pair.right, false))
                .collect();
        }
    }

    /// This render's verdicts, in key order, for the ledger.
    pub(super) fn finish(self) -> Option<Verdicts> {
        self.record.map(|mut verdicts| {
            verdicts.sort();
            verdicts
        })
    }
}

/// Drops compact posting indices from smaller groups whenever total cached
/// index heap exceeds `budget_bytes`.
fn enforce_index_budget(groups: &mut [RecordedHashGroup], budget_bytes: usize) {
    let mut indexed: Vec<(usize, usize, usize)> = groups
        .iter()
        .enumerate()
        .filter_map(|(idx, group)| {
            let bytes = group.index.as_deref()?.heap_bytes();
            Some((idx, group.members.len(), bytes))
        })
        .collect();
    let total: usize = indexed.iter().map(|&(_, _, bytes)| bytes).sum();
    if total <= budget_bytes {
        return;
    }
    // Prioritize groups with highest work saved per cached byte (`members^2 / bytes`),
    // cross-multiplied in u128 so compact huge groups are never evicted by bloated ones.
    indexed.sort_unstable_by(|left, right| {
        let lhs = u128::try_from(left.1)
            .unwrap_or(u128::MAX)
            .saturating_pow(2)
            .saturating_mul(u128::try_from(right.2.max(1)).unwrap_or(1));
        let rhs = u128::try_from(right.1)
            .unwrap_or(u128::MAX)
            .saturating_pow(2)
            .saturating_mul(u128::try_from(left.2.max(1)).unwrap_or(1));
        rhs.cmp(&lhs).then_with(|| left.0.cmp(&right.0))
    });
    let mut used = 0_usize;
    for (idx, _, bytes) in indexed {
        if used.saturating_add(bytes) <= budget_bytes {
            used = used.saturating_add(bytes);
        } else if let Some(group) = groups.get_mut(idx) {
            group.index = None;
        }
    }
}

/// [`RecoveryCache`] adapter backed by a mutable [`VerdictPass`].
pub(super) struct PassRecoveryCache<'a> {
    /// Active verdict pass holding carried state and record mode.
    pass: &'a mut VerdictPass,
    /// Current pass's fingerprint corpus.
    fingerprints: &'a [Fingerprint],
}

impl RecoveryCache for PassRecoveryCache<'_> {
    fn keep_indexes(&self) -> bool {
        self.pass.record.is_some()
    }

    fn has_carried(&self) -> bool {
        self.pass.carried.is_some()
    }

    fn is_settled(&self, index: usize) -> bool {
        self.pass
            .carried
            .as_ref()
            .is_some_and(|carried| carried.is_rescue_settled(index, self.fingerprints))
    }

    fn take_group(&mut self, hash: [u8; 32], members: &[usize]) -> Option<CarriedRecoveryGroup> {
        self.pass
            .carried
            .as_mut()?
            .take_recovery_group(hash, members)
    }
}

mod tree_memos;

impl PipelineSession {
    /// [PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS] The shared-subtree rescue
    /// over `pairs`, measuring only the pairs `pass` cannot vouch for.
    /// Returns how many it measured.
    pub(super) fn rescue_carrying(
        &self,
        pairs: &mut [CandidatePair],
        trees: &dyn crate::ast::TreeSource,
        context: &RescueContext<'_, RandomState, RandomState>,
        pass: &mut VerdictPass,
    ) -> Result<usize, crate::CoreError> {
        let fingerprints = self.store.fingerprints();
        let measured = pass.settle_rescue(pairs, fingerprints);
        apply_shared_subtree_rescue_in(pairs, measured, context, fingerprints, trees)?;
        pairs.sort_unstable_by_key(|pair| (pair.left, pair.right));
        pass.rescued(pairs);
        Ok(measured)
    }

    /// [PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS] The content gate over
    /// `pairs`, judging only the pairs `pass` cannot vouch for. Returns
    /// how many it judged.
    pub(super) fn gate_carrying(
        &self,
        pairs: &mut Vec<CandidatePair>,
        trees: &dyn crate::ast::TreeSource,
        parse_cache: &ParseCache,
        pass: &mut VerdictPass,
    ) -> Result<usize, crate::CoreError> {
        let fingerprints = self.store.fingerprints();
        pass.handing(pairs);
        let carried = |pair: &CandidatePair| pass.gate(pair, fingerprints);
        let judged = pairs.iter().filter(|pair| carried(pair).is_none()).count();
        let (sources, languages) = (&self.sources, &self.file_languages);
        apply_pair_content_gate(
            pairs,
            fingerprints,
            trees,
            sources,
            languages,
            parse_cache,
            &carried,
        )?;
        pass.judged(pairs);
        Ok(judged)
    }
}

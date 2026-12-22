//! [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] Re-pairing only what an edit
//! touched ([LIVE-PERF-BUDGETS]).
//!
//! The kept pair set is a function of bucket memberships alone. Each
//! structural (Merkle) bucket and each LSH band group emits its own star
//! ([`bucket_star`], [`emit_sorted_star`]); construction and the gate are
//! pure in the two endpoints ([`PairBuilder::admit`]); the batch build
//! sorts what survives. A pair is kept while any source still emits it,
//! which its source bits record.
//!
//! An edit changes only the buckets that held the changed files' old or
//! new records. Every other bucket keeps its members, so its star and the
//! bits it set are unchanged. A dirty bucket is re-starred in two steps:
//! the star its unchanged members alone would draw loses the bucket's
//! bit, then the bucket's full star sets it. Unchanged members keep their
//! relative order, so whenever the old star's centre was unchanged it is
//! the smallest unchanged member, and its pairs among unchanged members
//! are exactly the first step's; a centre in a changed file took its
//! pairs with it. Pairs touching a changed file never arrive here.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    hash::BuildHasher,
};

use deslop_index::live_invariants::{classify_band_restar, BandRestarAction};

use super::{
    builder::{band_source, bucket_star, PairBuilder, STRUCTURAL_SOURCE},
    order, CandidatePair,
};
use crate::{
    fingerprint::Fingerprint,
    lsh::{
        band_key, emit_sorted_star, BandKey, SignatureLookup, SignatureSlot, StoredSignature, BANDS,
    },
    state::FileId,
};

#[path = "delta/scan.rs"]
mod scan;

/// Result of incremental candidate pairing after an edit: surviving pairs,
/// count of records fed to re-pairing, and unchanged record indices whose
/// unchanged-to-unchanged incident pair set actually changed.
#[derive(Debug, Default)]
pub(crate) struct EditedPairs {
    /// Kept pairs with source bitmasks in `(left, right)` order.
    pub(crate) sourced: SourcedPairs,
    /// Records whose pairs were recomputed (changed records plus moved unchanged).
    pub(crate) fed: usize,
    /// Unchanged record indices whose unchanged-to-unchanged pairs entered or left.
    pub(crate) unsettled: Vec<usize>,
}

/// A kept pair as `(left, right, source bits)`, `left < right`.
pub(crate) type SourcedKey = (usize, usize, u64);

/// A bucket's pairing rule: draws `members`' star into `emit`.
type StarRule<'a> = &'a dyn Fn(&[usize], &mut dyn FnMut(usize, usize));

/// The live session's kept pairs, each with the bits of the sources that
/// emitted it, positionally 1:1.
#[derive(Debug, Default)]
pub(crate) struct SourcedPairs {
    /// The kept candidates in `(left, right)` order.
    pub(crate) pairs: Vec<CandidatePair>,
    /// Source bits per candidate.
    pub(crate) sources: Vec<u64>,
}

/// The structural hashes and band keys of records an edit removed: the
/// buckets they left are dirty even when no new record joins them.
#[derive(Debug, Default)]
pub(crate) struct RetiredKeys {
    /// Structural hashes of removed records.
    hashes: HashSet<[u8; 32]>,
    /// Band keys of removed records, per band.
    bands: Vec<HashSet<BandKey>>,
}

impl RetiredKeys {
    /// Records one removed record's keys.
    pub(crate) fn retire(
        &mut self,
        fingerprint: &Fingerprint,
        signature: Option<StoredSignature<'_>>,
    ) {
        let _new = self.hashes.insert(fingerprint.hash);
        let Some(signature) = signature else {
            return;
        };
        self.bands.resize_with(BANDS, HashSet::new);
        for (band, keys) in self.bands.iter_mut().enumerate() {
            let _new = keys.insert(band_key(signature, band));
        }
    }

    /// The removed records' keys in `band`.
    fn band(&self, band: usize) -> impl Iterator<Item = &BandKey> {
        self.bands.get(band).into_iter().flatten()
    }

    /// True when at least one retired record left `(band, key)`.
    fn contains_band_key(&self, band: usize, key: &BandKey) -> bool {
        self.bands.get(band).is_some_and(|keys| keys.contains(key))
    }
}

/// One live pass's corpus after an edit, and what the edit changed.
pub(crate) struct EditedCorpus<'a, S: BuildHasher> {
    /// Every live fingerprint, in path order.
    pub(crate) fingerprints: &'a [Fingerprint],
    /// One signature per fingerprint.
    pub(crate) signatures: &'a dyn SignatureLookup,
    /// Language per file.
    pub(crate) file_languages: &'a HashMap<FileId, &'static str, S>,
    /// Files whose records were replaced, added or removed.
    pub(crate) changed: &'a HashSet<FileId>,
    /// Keys of the records the edit removed.
    pub(crate) retired: &'a RetiredKeys,
    /// Flat record offset where the earliest retired file's sort key begins;
    /// every index `< retired_prefix_end` preceded every retired record.
    pub(crate) retired_prefix_end: usize,
}

impl<S: BuildHasher> EditedCorpus<'_, S> {
    /// The members of `group` outside every changed file.
    fn unchanged(&self, group: &[usize]) -> Vec<usize> {
        group
            .iter()
            .copied()
            .filter(|index| !self.is_changed(*index))
            .collect()
    }

    /// Whether record `index` belongs to a changed file.
    fn is_changed(&self, index: usize) -> bool {
        self.fingerprints
            .get(index)
            .is_some_and(|fingerprint| self.changed.contains(&fingerprint.file_id))
    }
}

/// [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] The kept pairs after an edit, from `carried` —
/// the previous kept pairs re-indexed into this corpus, sorted, none
/// touching a changed file — and the dirty buckets alone. Returns the
/// pairs and the records that were re-paired, in index order.
pub(crate) fn candidate_pairs_after_edit<S: BuildHasher + Sync>(
    corpus: &EditedCorpus<'_, S>,
    carried: Vec<SourcedKey>,
) -> Result<EditedPairs, crate::CoreError> {
    let builder = PairBuilder::new(
        corpus.fingerprints,
        corpus.signatures,
        Some(corpus.file_languages),
        false,
    );
    let changed: Vec<usize> = (0..corpus.fingerprints.len())
        .filter(|index| corpus.is_changed(*index))
        .collect();
    let mut book = SourceBook::new(carried);
    restar_structural(corpus, &builder, &changed, &mut book);
    let structural_scanned = book.scanned;
    restar_bands(corpus, &builder, &changed, &mut book)?;
    book.finish(corpus, &builder, &changed, structural_scanned)
}

/// Re-stars every structural bucket a changed record left or joined.
fn restar_structural<S: BuildHasher>(
    corpus: &EditedCorpus<'_, S>,
    builder: &PairBuilder<'_, S>,
    changed: &[usize],
    book: &mut SourceBook,
) {
    let rule = |members: &[usize], emit: &mut dyn FnMut(usize, usize)| {
        bucket_star(members, corpus.fingerprints, emit);
    };
    for run in structural_groups(corpus, changed) {
        for members in builder.language_groups(&run) {
            book.restar(corpus, builder, STRUCTURAL_SOURCE, &members, &rule);
        }
    }
}

/// Re-stars every band group a changed record left or joined, discovered in
/// one parallel pass over the signature store.
fn restar_bands<S: BuildHasher + Sync>(
    corpus: &EditedCorpus<'_, S>,
    builder: &PairBuilder<'_, S>,
    changed: &[usize],
    book: &mut SourceBook,
) -> Result<(), crate::CoreError> {
    for (band, groups) in scan::collect_dirty_band_groups(corpus, changed)? {
        let source = band_source(band);
        let mut changed_by_key = HashMap::<BandKey, Vec<usize>>::new();
        for &index in changed {
            if let Some(signature) = corpus.signatures.signature(index) {
                changed_by_key
                    .entry(band_key(signature, band))
                    .or_default()
                    .push(index);
            }
        }
        for (key, group) in groups {
            let retired_before_centre = corpus.retired.contains_band_key(band, &key)
                && group
                    .first()
                    .is_some_and(|&centre| centre >= corpus.retired_prefix_end);
            book.restar_band(
                corpus,
                builder,
                source,
                &group,
                retired_before_centre,
                changed_by_key.get(&key).map_or(&[], Vec::as_slice),
            );
        }
    }
    Ok(())
}

/// The members of every structural bucket a changed record left or
/// joined, each in index order.
fn structural_groups<S: BuildHasher>(
    corpus: &EditedCorpus<'_, S>,
    changed: &[usize],
) -> Vec<Vec<usize>> {
    let mut dirty = corpus.retired.hashes.clone();
    dirty.extend(
        changed
            .iter()
            .filter_map(|index| corpus.fingerprints.get(*index))
            .map(|fingerprint| fingerprint.hash),
    );
    let mut buckets: BTreeMap<[u8; 32], Vec<usize>> = BTreeMap::new();
    for (index, fingerprint) in corpus.fingerprints.iter().enumerate() {
        if dirty.contains(&fingerprint.hash) {
            buckets.entry(fingerprint.hash).or_default().push(index);
        }
    }
    buckets.into_values().collect()
}

/// The `band` keys of the records the edit removed and of every record
/// the changed files now hold.
pub(super) fn dirty_band_keys<S: BuildHasher>(
    corpus: &EditedCorpus<'_, S>,
    band: usize,
    changed: &[usize],
) -> HashSet<BandKey> {
    let mut dirty: HashSet<BandKey> = corpus.retired.band(band).copied().collect();
    dirty.extend(
        changed
            .iter()
            .filter_map(|index| corpus.signatures.signature(*index))
            .map(|signature| band_key(signature, band)),
    );
    dirty
}

/// A band key's first row, the cheap filter applied before a member's full key is built.
pub(super) fn first_row(key: &BandKey) -> Option<SignatureSlot> {
    key.first_chunk::<{ size_of::<SignatureSlot>() }>()
        .map(|bytes| SignatureSlot::from_le_bytes(*bytes))
}

/// The kept pairs while dirty buckets are re-starred.
struct SourceBook {
    /// Carried pairs, sorted by `(left, right)`.
    carried: Vec<SourcedKey>,
    /// Pairs this edit discovered, with their bits.
    added: HashMap<(usize, usize), u64>,
    /// Keys the gate refused during this edit.
    refused: HashSet<(usize, usize)>,
    /// Dirty buckets visited during this edit.
    dirty_buckets: usize,
    /// Pairs the dirty buckets' stars emitted.
    scanned: u64,
}

impl SourceBook {
    /// A book over the carried pairs, sorted for lookup. Carrying keeps
    /// them in order already; the sort makes lookup independent of that.
    fn new(mut carried: Vec<SourcedKey>) -> Self {
        carried.sort_unstable_by_key(|(left, right, _)| (*left, *right));
        Self {
            carried,
            added: HashMap::new(),
            refused: HashSet::new(),
            dirty_buckets: 0,
            scanned: 0,
        }
    }

    /// Re-stars one dirty sorted band bucket using the Kani-verified
    /// unchanged-centre bypass ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS]).
    fn restar_band<S: BuildHasher>(
        &mut self,
        corpus: &EditedCorpus<'_, S>,
        builder: &PairBuilder<'_, S>,
        source: u64,
        group: &[usize],
        retired_before_centre: bool,
        changed_members: &[usize],
    ) {
        match classify_band_restar(group, |idx| corpus.is_changed(idx), retired_before_centre) {
            BandRestarAction::Empty => self.dirty_buckets = self.dirty_buckets.saturating_add(1),
            BandRestarAction::UnchangedCentre(centre) => {
                self.dirty_buckets = self.dirty_buckets.saturating_add(1);
                for &other in changed_members {
                    self.scanned = self.scanned.saturating_add(1);
                    self.set(builder, order(centre, other), source);
                }
            }
            BandRestarAction::FullRestar => {
                self.restar(corpus, builder, source, group, &|members, emit| {
                    emit_sorted_star(members, emit);
                });
            }
        }
    }

    /// Re-stars one dirty bucket: its unchanged members' star loses
    /// `source`, then the full star sets it.
    fn restar<S: BuildHasher>(
        &mut self,
        corpus: &EditedCorpus<'_, S>,
        builder: &PairBuilder<'_, S>,
        source: u64,
        group: &[usize],
        rule: StarRule<'_>,
    ) {
        self.dirty_buckets = self.dirty_buckets.saturating_add(1);
        let unchanged = corpus.unchanged(group);
        rule(&unchanged, &mut |left, right| {
            self.clear(order(left, right), source);
        });
        rule(group, &mut |left, right| {
            self.scanned = self.scanned.saturating_add(1);
            self.set(builder, order(left, right), source);
        });
    }

    /// The carried row for `key`, if any.
    fn carried_mut(&mut self, key: (usize, usize)) -> Option<&mut SourcedKey> {
        let position = self
            .carried
            .binary_search_by_key(&key, |(left, right, _)| (*left, *right))
            .ok()?;
        self.carried.get_mut(position)
    }

    /// Withdraws `source` from `key`.
    fn clear(&mut self, key: (usize, usize), source: u64) {
        if let Some(row) = self.carried_mut(key) {
            row.2 &= !source;
        } else if let Some(mask) = self.added.get_mut(&key) {
            *mask &= !source;
        }
    }

    /// Records that `source` emits `key`, admitting a key not yet kept.
    fn set<S: BuildHasher>(
        &mut self,
        builder: &PairBuilder<'_, S>,
        key: (usize, usize),
        source: u64,
    ) {
        if let Some(row) = self.carried_mut(key) {
            row.2 |= source;
        } else if let Some(mask) = self.added.get_mut(&key) {
            *mask |= source;
        } else if self.refused.contains(&key) {
            // Refused earlier in this edit: no source can admit it now.
        } else if builder.admit(key).is_some() {
            let _new = self.added.insert(key, source);
        } else {
            let _new = self.refused.insert(key);
        }
    }

    /// Every pair some source still emits, constructed and in key order,
    /// alongside the unchanged record indices whose unchanged-to-unchanged
    /// pair set changed.
    fn finish<S: BuildHasher + Sync>(
        self,
        corpus: &EditedCorpus<'_, S>,
        builder: &PairBuilder<'_, S>,
        changed: &[usize],
        structural_scanned: u64,
    ) -> Result<EditedPairs, crate::CoreError> {
        let unsettled = self.moved_unchanged_endpoints(corpus);
        let fed = changed.len().saturating_add(unsettled.len());
        tracing::info!(
            re_paired = fed,
            dirty_buckets = self.dirty_buckets,
            unsettled = unsettled.len(),
            structural_scanned,
            "pairs: re-paired after edit"
        );
        let lsh_scanned = self.scanned.saturating_sub(structural_scanned);
        let rows = self.live_rows();
        let sourced = scan::resolve_live_rows(&rows, builder)?;
        tracing::info!(
            footprint_mib = crate::observe::footprint_mib(),
            kept = sourced.pairs.len(),
            lsh_scanned,
            "pairs: post-lsh"
        );
        Ok(EditedPairs {
            sourced,
            fed,
            unsettled,
        })
    }

    /// Unchanged record indices whose unchanged-to-unchanged incident pairs
    /// entered (`added` with non-zero mask) or vanished (`carried` with mask 0).
    /// Pairs touching a changed file never enter `ExactClones` for an unchanged
    /// file pair and never alter an unchanged family's membership unnoticed.
    fn moved_unchanged_endpoints<S: BuildHasher>(
        &self,
        corpus: &EditedCorpus<'_, S>,
    ) -> Vec<usize> {
        let mut endpoints: Vec<usize> = self
            .carried
            .iter()
            .filter(|(_, _, mask)| *mask == 0)
            .flat_map(|&(left, right, _)| [left, right])
            .chain(
                self.added
                    .iter()
                    .filter(|&(&(left, right), &mask)| {
                        mask != 0 && !corpus.is_changed(left) && !corpus.is_changed(right)
                    })
                    .flat_map(|(&(left, right), _)| [left, right]),
            )
            .collect();
        endpoints.sort_unstable();
        endpoints.dedup();
        endpoints
    }

    /// The rows some source still emits, in key order.
    fn live_rows(self) -> Vec<SourcedKey> {
        let added = self
            .added
            .into_iter()
            .map(|((left, right), mask)| (left, right, mask));
        let mut rows: Vec<SourcedKey> = self
            .carried
            .into_iter()
            .chain(added)
            .filter(|(_, _, mask)| *mask != 0)
            .collect();
        rows.sort_unstable_by_key(|(left, right, _)| (*left, *right));
        rows
    }
}

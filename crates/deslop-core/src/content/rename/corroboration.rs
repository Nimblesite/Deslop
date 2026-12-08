//! [TECH-PMATCH-BAKER] The modal bijection and the corroboration ledger
//! read off one pair's aligned identifier positions.

use std::collections::BTreeMap;

use super::{pair_counts, substituted_pairs, RENAME_CORROBORATION_MIN_OCCURRENCES};

/// The bidirectionally-modal substitution test shared by the substance
/// and rename measures: a position is explained when its pair is the
/// modal partner in both directions. A genuine rename maps every
/// occurrence of a name to one new name; scattergun similarity does
/// not. The caller chooses the population: [`mapping_consistency`]
/// maps over every identifier position (identity included), while
/// [`rename_mapping`] maps over the substituted pairs alone.
pub(in crate::content) struct ModalBijection {
    /// Modal partner of each left key.
    forward: BTreeMap<u64, u64>,
    /// Modal partner of each right key.
    backward: BTreeMap<u64, u64>,
}

impl ModalBijection {
    /// Builds both modal maps from one pre-aggregated pair-count table.
    /// Because [`BTreeMap`] iterates in ascending `(left, right)` order, both
    /// forward (`left -> right`) and backward (`right -> left`) scans visit
    /// partner candidates in strictly ascending key order, preserving exact
    /// smallest-partner tie-breaking while allocating one map instead of six.
    pub(in crate::content) fn from_counts(counts: &BTreeMap<(u64, u64), usize>) -> Self {
        let mut fwd_modes: BTreeMap<u64, (u64, usize)> = BTreeMap::new();
        let mut bwd_modes: BTreeMap<u64, (u64, usize)> = BTreeMap::new();
        for (&(left, right), &count) in counts {
            record_mode(&mut fwd_modes, left, right, count);
            record_mode(&mut bwd_modes, right, left, count);
        }
        Self {
            forward: fwd_modes.into_iter().map(|(k, (p, _))| (k, p)).collect(),
            backward: bwd_modes.into_iter().map(|(k, (p, _))| (k, p)).collect(),
        }
    }

    /// True when the bijection contains no mappings.
    pub(in crate::content) fn is_empty(&self) -> bool {
        self.forward.is_empty()
    }

    /// True when the pair is the modal partner in both directions.
    pub(in crate::content) fn explains(&self, (left, right): &(u64, u64)) -> bool {
        self.forward.get(left) == Some(right) && self.backward.get(right) == Some(left)
    }
}

/// Updates the modal partner for `key`, breaking ties toward the earliest
/// (smallest) partner seen.
fn record_mode(modes: &mut BTreeMap<u64, (u64, usize)>, key: u64, partner: u64, count: usize) {
    let best = modes.entry(key).or_insert((partner, count));
    if count > best.1 {
        *best = (partner, count);
    }
}

/// [FUSED-CONTENT-GATE-CALL-TARGET] [TECH-PMATCH-BAKER] One pair's
/// corroboration ledger: which of its substitutions are repeated
/// rename evidence rather than unconstrained wildcards.
///
/// Built once per pair and asked about as many substitutions as the
/// caller has questions — every receiver a changed call target is
/// selected on reads the same ledger.
pub(in crate::content) struct Corroboration {
    /// Occurrences of each substituted key pair.
    counts: BTreeMap<(u64, u64), usize>,
    /// Whether every substitution follows the modal bijection; one
    /// name mapped two ways corroborates nothing anywhere.
    consistent: bool,
}

impl Corroboration {
    /// Reads the ledger of one pair's aligned identifier positions.
    pub(in crate::content) fn over(identifiers: &[(u64, u64)]) -> Self {
        let substitutions = substituted_pairs(identifiers);
        let counts = pair_counts(substitutions.iter().copied());
        let bijection = ModalBijection::from_counts(&counts);
        Self {
            consistent: substitutions.iter().all(|pair| bijection.explains(pair)),
            counts,
        }
    }

    /// A repeated, unambiguous substitution inside a contradiction-free
    /// mapping — the rename evidence [TECH-PMATCH-BAKER] recognises.
    pub(in crate::content) fn admits(&self, keys: (u64, u64)) -> bool {
        keys.0 != keys.1
            && self.consistent
            && self.counts.get(&keys).copied().unwrap_or_default()
                >= RENAME_CORROBORATION_MIN_OCCURRENCES
    }
}

//! Identifier-vector classes of one frontier length
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-CLASS-SPLIT]).
//!
//! `is_consistent` admits a pair only when some identifier position is
//! substituted and corroborated, so two members whose identifier keys agree
//! at every varying identifier column can never pass it. Members are grouped
//! into classes by that identifier vector and each half-identity anchor is
//! split by the bits of the class rank: a member files the anchor under
//! `prefix` where its bit is clear and under `full` where it is set. Two
//! members of different classes differ in one bit and meet there; two
//! members of one class never meet through a half-identity anchor.

use super::{
    keys::{MemberKeys, RecoveryKey},
    summary::{frontier_at, mix_u64, LeafSummary, MemberSummary, FNV_OFFSET},
};
use crate::fnv::{sort_small_or_std, SmallMap};

/// Same-class pairs must be at least one in this many of all pairs before
/// the split replaces the symmetric anchors: below it the split multiplies
/// keys by the bit count and prunes almost nothing.
const SPLIT_MIN_SAME_CLASS_SHARE: usize = 4;
/// Discriminants mixed into [`anchor_digest`] so the two anchor shapes
/// never share a digest by construction.
const POS_KEY_TAG: u64 = 1;
/// See [`POS_KEY_TAG`].
const CORROBORATED_TAG: u64 = 2;

/// Class rank per identifier vector for the members of one frontier length.
#[derive(Debug, Default)]
pub(super) struct IdClasses {
    /// Rank of each identifier vector, most populous class first.
    rank: SmallMap<Vec<u64>, usize>,
    /// Bits that tell every rank apart.
    bits: u32,
    /// Whether enough pairs share a class for the split to pay.
    splits: bool,
}

impl IdClasses {
    /// Classes of the members at `indices` over the identifier columns `id_cols`.
    pub(super) fn build(
        id_cols: &[usize],
        indices: &[usize],
        members: &[MemberSummary<'_>],
    ) -> Self {
        let mut scored = class_populations(id_cols, indices, members);
        sort_small_or_std(&mut scored, |left, right| {
            right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0))
        });
        let bits = usize::BITS.saturating_sub(scored.len().saturating_sub(1).leading_zeros());
        let splits = split_pays(&scored);
        let mut rank = SmallMap::default();
        if splits {
            for (index, (vector, _)) in scored.into_iter().enumerate() {
                rank.insert(vector, index);
            }
        }
        Self { rank, bits, splits }
    }

    /// Files a member's half-identity `anchors`: split by class bit when the
    /// split pays, symmetric otherwise.
    pub(super) fn file_anchors(
        &self,
        leaves: &[LeafSummary<'_>],
        id_cols: &[usize],
        anchors: Vec<RecoveryKey>,
        out: &mut MemberKeys,
    ) {
        let Some(&rank) = self
            .rank
            .get(&id_vector(leaves, id_cols))
            .filter(|_| self.splits)
        else {
            out.symmetric.extend(anchors);
            return;
        };
        self.push_split_bits(rank, &anchors, out);
    }

    /// Like [`Self::file_anchors`] for an incremental arriving member: a novel
    /// identifier vector under an active multi-bit split files on bit `0` in
    /// both `prefix` and `full`, meeting every settled member sharing `anchor`.
    pub(super) fn file_anchors_incremental(
        &self,
        leaves: &[LeafSummary<'_>],
        id_cols: &[usize],
        anchors: Vec<RecoveryKey>,
        out: &mut MemberKeys,
    ) {
        if !self.splits {
            out.symmetric.extend(anchors);
            return;
        }
        if let Some(&rank) = self.rank.get(&id_vector(leaves, id_cols)) {
            self.push_split_bits(rank, &anchors, out);
            return;
        }
        for anchor in anchors.iter().filter_map(anchor_digest) {
            let key = RecoveryKey::ClassSplit { bit: 0, anchor };
            out.prefix.push(key);
            out.full.push(key);
        }
    }

    /// True unless `self` split with `bits == 0` (one universal class, so
    /// settled members filed zero `ClassSplit` keys) and `leaves` introduces a
    /// distinct identifier vector.
    pub(super) fn compatible_with(&self, leaves: &[LeafSummary<'_>], id_cols: &[usize]) -> bool {
        !self.splits || self.bits > 0 || self.rank.get(&id_vector(leaves, id_cols)).is_some()
    }

    /// Files every `ClassSplit` bit of `rank` for each anchor in `anchors`.
    fn push_split_bits(&self, rank: usize, anchors: &[RecoveryKey], out: &mut MemberKeys) {
        for anchor in anchors.iter().filter_map(anchor_digest) {
            for bit in 0..self.bits {
                let key = RecoveryKey::ClassSplit { bit, anchor };
                if (rank >> bit) & 1 == 0 {
                    out.prefix.push(key);
                } else {
                    out.full.push(key);
                }
            }
        }
    }
}

/// A member's identifier keys at `id_cols`, the exact values
/// `rename_mapping` compares.
fn id_vector(leaves: &[LeafSummary<'_>], id_cols: &[usize]) -> Vec<u64> {
    id_cols
        .iter()
        .map(|&pos| leaves.get(pos).map_or(0, |leaf| leaf.key))
        .collect()
}

/// Each distinct identifier vector with its member count.
fn class_populations(
    id_cols: &[usize],
    indices: &[usize],
    members: &[MemberSummary<'_>],
) -> Vec<(Vec<u64>, usize)> {
    let mut vectors: Vec<Vec<u64>> = indices
        .iter()
        .filter_map(|&idx| frontier_at(members, idx))
        .map(|leaves| id_vector(leaves, id_cols))
        .collect();
    vectors.sort_unstable();
    let mut scored: Vec<(Vec<u64>, usize)> = Vec::new();
    for vector in vectors {
        match scored.last_mut() {
            Some((last, count)) if *last == vector => *count = count.saturating_add(1),
            _ => scored.push((vector, 1)),
        }
    }
    scored
}

/// Whether same-class pairs reach [`SPLIT_MIN_SAME_CLASS_SHARE`] of all pairs.
fn split_pays(scored: &[(Vec<u64>, usize)]) -> bool {
    let pairs = |count: usize| count.saturating_mul(count.saturating_sub(1)) / 2;
    let total: usize = scored.iter().map(|(_, count)| count).sum();
    let same: usize = scored.iter().map(|&(_, count)| pairs(count)).sum();
    same.saturating_mul(SPLIT_MIN_SAME_CLASS_SHARE) >= pairs(total)
}

/// Digest of a half-identity anchor; `None` for any other key.
fn anchor_digest(key: &RecoveryKey) -> Option<u64> {
    match *key {
        RecoveryKey::PosKey { pos, digest } => Some(mix_words(&[POS_KEY_TAG, pos.into(), digest])),
        RecoveryKey::HalfIdCorroborated {
            pos,
            digest,
            kind,
            first,
            second,
            len_diff,
            side,
            byte,
        } => Some(mix_words(&[
            CORROBORATED_TAG,
            pos.into(),
            digest,
            kind.into(),
            first.into(),
            second.into(),
            u64::from_le_bytes(len_diff.to_le_bytes()),
            side.into(),
            byte.into(),
        ])),
        _ => None,
    }
}

/// FNV-1a fold of `words`.
fn mix_words(words: &[u64]) -> u64 {
    words
        .iter()
        .fold(FNV_OFFSET, |state, &word| mix_u64(state, word))
}

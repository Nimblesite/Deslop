//! [FUSED-CONTENT-GATE-LITERAL-BOUND] Per-scan memo of each endpoint's heaviest literal
//! and of its text's shingles: an endpoint in a star is read once, not once per partner.

use std::{collections::HashMap, hash::BuildHasher};

use super::GateShared;
use crate::{
    content::literal_bound::{
        carried_texts, heaviest_literal, shingles, shingles_clear_floor, HeaviestLiteral,
    },
    fingerprint::Fingerprint,
    pair::CandidatePair,
};

/// One scan's heaviest-literal facts, computed once per judged endpoint.
/// Sparse, so a worker's gate holds only the endpoints it read
/// ([FUSED-CONTENT-GATE-MEMO-SPARSE]).
#[derive(Default)]
pub(super) struct LiteralBoundMemo {
    /// The endpoint's heaviest literal, once resolved.
    heaviest: HashMap<usize, Option<HeaviestLiteral>>,
    /// The carried endpoint's text shingles, once a pair needed them.
    shingles: HashMap<usize, Vec<u64>>,
}

impl LiteralBoundMemo {
    /// True when a literal-carried endpoint is paired with different text.
    pub(super) fn refuses<L: BuildHasher>(
        &mut self,
        pair: &CandidatePair,
        left: &Fingerprint,
        right: &Fingerprint,
        shared: &GateShared<'_, L>,
    ) -> bool {
        let left = self.resolve(pair.left, left, shared);
        let right = self.resolve(pair.right, right, shared);
        let Some((left, right)) = carried_texts(left, right, shared.sources) else {
            return false;
        };
        left != right && !self.near_copies((pair.left, left), (pair.right, right))
    }

    /// Every endpoint this memo holds a fact for.
    #[cfg(test)]
    pub(super) fn held(&self) -> impl Iterator<Item = usize> + '_ {
        self.heaviest.keys().chain(self.shingles.keys()).copied()
    }

    /// Whether two differing endpoint texts share enough shingles.
    fn near_copies(&mut self, left: (usize, &[u8]), right: (usize, &[u8])) -> bool {
        self.remember(left);
        self.remember(right);
        self.known(left.0)
            .zip(self.known(right.0))
            .is_some_and(|(left, right)| shingles_clear_floor(left, right))
    }

    /// Shingles one endpoint's text the first time a pair needs it.
    fn remember(&mut self, (index, text): (usize, &[u8])) {
        let _ = self.shingles.entry(index).or_insert_with(|| shingles(text));
    }

    /// One endpoint's remembered shingles.
    fn known(&self, index: usize) -> Option<&[u64]> {
        self.shingles.get(&index).map(Vec::as_slice)
    }

    /// Memoizes one endpoint's heaviest literal by fingerprint index.
    fn resolve<L: BuildHasher>(
        &mut self,
        index: usize,
        fingerprint: &Fingerprint,
        shared: &GateShared<'_, L>,
    ) -> Option<HeaviestLiteral> {
        *self
            .heaviest
            .entry(index)
            .or_insert_with(|| heaviest_literal(&shared.tree_index, fingerprint))
    }
}

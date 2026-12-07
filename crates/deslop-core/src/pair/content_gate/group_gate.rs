//! Pre-resolved [`GateLookup`] implementation for indexed copy recovery
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
//!
//! Serves every endpoint's pre-resolved content frontier and literal-bound
//! facts in `O(1)` slice lookups while routing every verdict through the
//! single [`super::gate_verdict`] function.

use std::hash::BuildHasher;

use super::{
    authored_scope::AuthoredScopeMemo, gate_verdict, log_gate_verdict, GateLookup, GateShared,
};
use crate::{
    content::{
        literal_bound::{carried_texts, shingles_clear_floor},
        recovery_keys::ResolvedMember,
        ContentPair,
    },
    fingerprint::{endpoint_pair, Fingerprint},
    pair::CandidatePair,
};

/// Per-group content gate backed by pre-resolved [`ResolvedMember`] slices.
pub(crate) struct GroupGate<'a, L: BuildHasher> {
    /// Pass-wide immutable corpus inputs.
    shared: &'a GateShared<'a, L>,
    /// Cached authored-declaration roles for the one-vs-many guard.
    authored_scope: AuthoredScopeMemo,
    /// Pre-resolved member frontiers and heaviest literals (`1:1` with group positions).
    resolved: &'a [ResolvedMember],
    /// Active `(left_pos, right_pos)` pair currently judged by [`gate_verdict`].
    active: Option<(usize, usize)>,
}

impl<'a, L: BuildHasher> GroupGate<'a, L> {
    /// Opens a pre-resolved gate over one recovery group's resolved members.
    pub(crate) fn new(shared: &'a GateShared<'a, L>, resolved: &'a [ResolvedMember]) -> Self {
        Self {
            shared,
            authored_scope: AuthoredScopeMemo::default(),
            resolved,
            active: None,
        }
    }

    /// Applies the single [`gate_verdict`] to `pair` using pre-resolved slot indices
    /// `(left_pos, right_pos)` aligned with `(pair.left, pair.right)`.
    pub(crate) fn admits_at(
        &mut self,
        pair: &CandidatePair,
        left_pos: usize,
        right_pos: usize,
        fingerprints: &[Fingerprint],
    ) -> bool {
        let Some((left, right)) = endpoint_pair(fingerprints, pair.left, pair.right) else {
            return false;
        };
        self.active = Some((left_pos, right_pos));
        let verdict = gate_verdict(pair, left, right, self);
        log_gate_verdict(left, right, &verdict);
        verdict.admitted()
    }
}

impl<L: BuildHasher> GateLookup<L> for GroupGate<'_, L> {
    fn shared(&self) -> &GateShared<'_, L> {
        self.shared
    }

    fn one_to_many(
        &mut self,
        pair: &CandidatePair,
        left: &Fingerprint,
        right: &Fingerprint,
    ) -> bool {
        self.authored_scope
            .one_to_many(pair, left, right, &self.shared.scopes)
    }

    fn literal_bound_refuses(
        &mut self,
        _pair: &CandidatePair,
        _left: &Fingerprint,
        _right: &Fingerprint,
    ) -> bool {
        let Some((left_pos, right_pos)) = self.active else {
            return false;
        };
        let Some((left_m, right_m)) = self
            .resolved
            .get(left_pos)
            .zip(self.resolved.get(right_pos))
        else {
            return false;
        };
        let Some((left_bytes, right_bytes)) =
            carried_texts(left_m.heaviest, right_m.heaviest, self.shared.sources)
        else {
            return false;
        };
        left_bytes != right_bytes
            && !shingles_clear_floor(&left_m.carried_shingles, &right_m.carried_shingles)
    }

    fn content_pair(&mut self, _left: &Fingerprint, _right: &Fingerprint) -> ContentPair {
        let Some((left_pos, right_pos)) = self.active else {
            return ResolvedMember::pair(None, None);
        };
        ResolvedMember::pair(self.resolved.get(left_pos), self.resolved.get(right_pos))
    }
}

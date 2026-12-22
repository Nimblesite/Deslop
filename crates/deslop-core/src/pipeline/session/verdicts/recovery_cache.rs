//! [PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY] Recovery-cache adapter and session
//! memory budget enforcement for [`super::VerdictPass`].

use super::VerdictPass;
use crate::{
    fingerprint::Fingerprint,
    pair::{CarriedRecoveryGroup, RecordedHashGroup, RecoveryCache},
};

/// Drops compact posting indices from smaller groups whenever total cached
/// index heap exceeds `budget_bytes`.
pub(super) fn enforce_index_budget(groups: &mut [RecordedHashGroup], budget_bytes: usize) {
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
pub(in crate::pipeline::session) struct PassRecoveryCache<'a> {
    /// Active verdict pass holding carried state and record mode.
    pub(super) pass: &'a mut VerdictPass,
    /// Current pass's fingerprint corpus.
    pub(super) fingerprints: &'a [Fingerprint],
}

impl RecoveryCache for PassRecoveryCache<'_> {
    fn keep_indexes(&self) -> bool {
        self.pass.keeps_record()
    }

    fn has_carried(&self) -> bool {
        self.pass.has_carried()
    }

    fn is_settled(&self, index: usize) -> bool {
        self.pass.is_rescue_settled(index, self.fingerprints)
    }

    fn take_group(&mut self, hash: [u8; 32], members: &[usize]) -> Option<CarriedRecoveryGroup> {
        self.pass.take_recovery_group(hash, members)
    }
}

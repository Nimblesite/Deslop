//! [FUSED-CONTENT-GATE-AUTHORED-RUN] A method is not two adjacent methods.

use std::{collections::HashMap, hash::BuildHasher};

use crate::{cluster::scope::DeclarationScopes, fingerprint::Fingerprint, pair::CandidatePair};

/// One scan's AST scope facts, computed once per judged endpoint.
#[derive(Default)]
pub(super) struct AuthoredScopeMemo {
    /// Whether the endpoint exactly names one whole function declaration.
    single: HashMap<usize, bool>,
    /// Whether a non-single endpoint opens and closes on whole functions.
    run: HashMap<usize, bool>,
}

impl AuthoredScopeMemo {
    /// True when an edge mistakes one method for a run of several methods.
    pub(super) fn one_to_many<L: BuildHasher>(
        &mut self,
        pair: &CandidatePair,
        left: &Fingerprint,
        right: &Fingerprint,
        scopes: &DeclarationScopes<'_, L>,
    ) -> bool {
        if left.hash == right.hash {
            return false;
        }
        let left_single = cached(&mut self.single, pair.left, || {
            scopes.aligned_function(left).is_some()
        });
        let right_single = cached(&mut self.single, pair.right, || {
            scopes.aligned_function(right).is_some()
        });
        let other = match (left_single, right_single) {
            (true, false) => Some((pair.right, right)),
            (false, true) => Some((pair.left, left)),
            _ => None,
        };
        other.is_some_and(|(index, member)| {
            cached(&mut self.run, index, || scopes.aligned_function_run(member))
        })
    }
}

impl AuthoredScopeMemo {
    /// Every endpoint this memo holds a fact for.
    #[cfg(test)]
    pub(super) fn held(&self) -> impl Iterator<Item = usize> + '_ {
        self.single.keys().chain(self.run.keys()).copied()
    }
}

/// Memoizes one AST fact by fingerprint index. Sparse: a gate holds facts
/// only for the endpoints it judged, never a slot per corpus fingerprint
/// ([FUSED-CONTENT-GATE-MEMO-SPARSE]).
fn cached(
    slots: &mut HashMap<usize, bool>,
    index: usize,
    calculate: impl FnOnce() -> bool,
) -> bool {
    *slots.entry(index).or_insert_with(calculate)
}

//! [FUSED-CONTENT-GATE-RENAME] The rename test: the Type-2 definition
//! itself, asked of a pair before any anchor-mass pricing.

use std::{
    collections::{BTreeMap, HashMap},
    hash::BuildHasher,
};

use super::{
    super::frontier::{leaf_bytes, MemberContent, Population},
    affirming_literal_count, RenameInputs, RenameMapping,
};
use crate::{content::PairScope, state::FileId};

/// Whether the pair is one code written twice under a consistent
/// renaming: the frontiers align, no substituted identifier position
/// contradicts the modal bijection, at least one substitution is
/// corroborated, and the copy keeps at least as many names as it
/// renames. A substitution is corroborated by the same symbol renamed
/// the same way twice, by a literal echoing it, or by sibling symbols
/// renamed by the same transformation ([`transformation_siblings`]).
/// A literal that drifted with the rename is not evidence *against*
/// the copy, so it cannot refuse it. One name mapped two ways still
/// does; a family whose every name appears once proves no rename; and
/// a family that renames more than it keeps is a different vocabulary
/// over one shape — the scaffolding the gate exists to refuse, where
/// nothing outside the substitution vouches.
///
/// [FUSED-SHARED-SUBTREE-CORE] The aligned core of a rescued pair is
/// asked the vocabulary clause only through its literals: the rescue's
/// overlap and token floors measure `__ident__`-collapsed kinds and vouch
/// for nothing about names, and a near-miss method that renames every
/// local keeps nothing by the count. A core is excused unless aligned
/// literal positions exist and none affirms the copy — the #134 stride
/// condition under which the rename axis is already zero.
pub(super) fn is_consistent<S: BuildHasher>(
    canonical: &MemberContent,
    member: &MemberContent,
    sources: &HashMap<FileId, Vec<u8>, S>,
    scope: PairScope,
    inputs: &RenameInputs,
    base_mapping: &RenameMapping,
) -> bool {
    let RenameInputs {
        positions,
        echoes,
        id_counts,
        ..
    } = inputs;
    if base_mapping.constrained != base_mapping.explained {
        return false;
    }
    let affirming = affirming_literal_count(positions, echoes);
    if !keeps_its_vocabulary(scope, base_mapping, positions.len(), affirming) {
        return false;
    }
    if base_mapping.corroborated > 0 {
        return true;
    }
    if id_counts.len() < 2 {
        return false;
    }
    has_transformation_sibling(canonical, member, sources)
}

/// True when at least two distinct substituted identifier pairs share a
/// stripped transformation core, corroborating both under a contradiction-free
/// bijection.
fn has_transformation_sibling<S: BuildHasher>(
    canonical: &MemberContent,
    member: &MemberContent,
    sources: &HashMap<FileId, Vec<u8>, S>,
) -> bool {
    let cores = substitution_cores(canonical, member, sources);
    let mut seen = std::collections::BTreeSet::new();
    cores.into_values().any(|core| !seen.insert(core))
}

/// The vocabulary clause: a copy keeps at least as many names as it
/// renames. A rescued core is excused unless its aligned literals exist
/// and none is preserved or echoed ([FUSED-SHARED-SUBTREE-CORE]).
fn keeps_its_vocabulary(
    scope: PairScope,
    mapping: &RenameMapping,
    aligned_literals: usize,
    affirming_literals: usize,
) -> bool {
    let literals_vouch = aligned_literals == 0 || affirming_literals > 0;
    (scope.core && literals_vouch) || mapping.identity >= mapping.renamed
}

/// The distinct substituted identifier pairs of the aligned frontiers,
/// each with the transformation its raw bytes apply.
fn substitution_cores<S: BuildHasher>(
    canonical: &MemberContent,
    member: &MemberContent,
    sources: &HashMap<FileId, Vec<u8>, S>,
) -> BTreeMap<(u64, u64), (Vec<u8>, Vec<u8>)> {
    let mut cores = BTreeMap::new();
    for (index, (left, right)) in canonical.keys.iter().zip(member.keys.iter()).enumerate() {
        let identifiers =
            left.population == Population::Identifier && right.population == Population::Identifier;
        if !identifiers || left.key == right.key || cores.contains_key(&(left.key, right.key)) {
            continue;
        }
        let bytes = leaf_bytes(canonical, index, sources).zip(leaf_bytes(member, index, sources));
        if let Some((from, to)) = bytes {
            let _previous = cores.insert((left.key, right.key), strip_common_affixes(from, to));
        }
    }
    cores
}

/// Delegates to the formally verified `deslop_index::gate_math::strip_common_affixes`
/// so the rename gate and recovery index share one exact definition.
fn strip_common_affixes(left: &[u8], right: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let (left_core, right_core) = deslop_index::gate_math::strip_common_affixes(left, right);
    (left_core.to_vec(), right_core.to_vec())
}

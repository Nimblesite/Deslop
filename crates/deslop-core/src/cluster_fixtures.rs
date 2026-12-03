//! Fused-cluster fixtures for the pair-recovery, information and
//! cluster-filter suites.
//!
//! Five test modules built the same shapes by hand: a family over a
//! member list and an edge list, a fully connected component over
//! `0..size`, the member-list view a partition suite compares clusters
//! through, and one file's fingerprints over `hashes`. One builder for
//! each, so a suite states its shape and never its struct literal. The
//! exact fingerprint of a normalised subtree — hash, file, byte range
//! and node count — is [`fingerprint_of`], for suites that build trees
//! by hand and need the fingerprint the pipeline would give them.
//!
//! Compiled only for tests, on the same gate as
//! [`crate::registry_fixtures`]: this crate's own `#[cfg(test)]` modules
//! reach it directly, and its integration suites enable it through the
//! `test-support` feature already carried in the dev-dependencies.

use std::path::PathBuf;

use crate::{
    ast::{ByteRange, NormalizedNode},
    fingerprint::{subtree_hash, Fingerprint, HashScratch},
    pair::{CandidatePair, FusedCluster, FusedEdge},
    state::FileRegistry,
};

/// The one file every fingerprint of [`tagged_fingerprints`] belongs to.
pub const TAGGED_FILE: &str = "mixed.rs";

/// The byte range every fingerprint of [`tagged_fingerprints`] covers:
/// a token range, because the suites using it read only the hash and
/// the node count.
pub const TAGGED_RANGE: ByteRange = ByteRange { start: 0, end: 1 };

/// The node count every fingerprint of [`tagged_fingerprints`] carries.
pub const TAGGED_NODE_COUNT: usize = 40;

/// A family over `members` whose discovery edges are the
/// `(left, right)` pairs in `edges`; no shape family.
#[must_use]
pub fn family(members: &[usize], edges: &[(usize, usize)]) -> FusedCluster {
    FusedCluster {
        members: members.to_vec(),
        edges: edges
            .iter()
            .map(|&(left, right)| FusedEdge { left, right })
            .collect(),
        shape_family: None,
    }
}

/// A fully connected component over member indices `0..size`: every
/// unordered pair is an edge; no shape family.
#[must_use]
pub fn fully_connected(size: usize) -> FusedCluster {
    let members: Vec<usize> = (0..size).collect();
    let edges: Vec<FusedEdge> = members
        .iter()
        .flat_map(|left| {
            members
                .iter()
                .filter(move |right| *right > left)
                .map(move |right| FusedEdge {
                    left: *left,
                    right: *right,
                })
        })
        .collect();
    FusedCluster {
        members,
        edges,
        shape_family: None,
    }
}

/// The member index lists of `clusters`, in order — the view a partition
/// suite compares, so an assertion reads as the families it expects.
#[must_use]
pub fn member_lists(clusters: &[FusedCluster]) -> Vec<Vec<usize>> {
    clusters
        .iter()
        .map(|cluster| cluster.members.clone())
        .collect()
}

/// One fingerprint per entry of `hashes`, all over [`TAGGED_RANGE`] of
/// one registered [`TAGGED_FILE`], so member index == position in
/// `hashes`.
#[must_use]
pub fn tagged_fingerprints(hashes: &[[u8; 32]]) -> Vec<Fingerprint> {
    let mut registry = FileRegistry::new();
    let file_id = registry.register(PathBuf::from(TAGGED_FILE));
    hashes
        .iter()
        .map(|hash| Fingerprint {
            hash: *hash,
            file_id,
            byte_range: TAGGED_RANGE,
            node_count: TAGGED_NODE_COUNT,
        })
        .collect()
}

/// The `(left, right)` fingerprint indices of `pairs`, in order — the view
/// a suite compares candidate or recovered pairs through.
#[must_use]
pub fn pair_keys(pairs: &[CandidatePair]) -> Vec<(usize, usize)> {
    pairs.iter().map(|pair| (pair.left, pair.right)).collect()
}

/// The exact fingerprint of `tree`'s own subtree: its Merkle hash, file,
/// byte range and node count, as the pipeline would fingerprint it.
#[must_use]
pub fn fingerprint_of(tree: &NormalizedNode) -> Fingerprint {
    Fingerprint {
        hash: subtree_hash(tree, &mut HashScratch::default()),
        file_id: tree.file_id,
        byte_range: tree.byte_range,
        node_count: tree.subtree_node_count(),
    }
}

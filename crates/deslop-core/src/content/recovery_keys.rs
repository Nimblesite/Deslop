//! Witness-tied recovery key extraction from real resolved content frontiers
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
//!
//! Lives inside `content/` so [`super::frontier::MemberContent`],
//! [`super::frontier::Population`], and [`super::literal_bound::HeaviestLiteral`]
//! remain encapsulated; exposes one parallel entry point that runs on the
//! persistent Step 1 worker pool (`crate::shard::map_chunks`).

use std::{collections::HashMap, hash::BuildHasher, num::NonZeroUsize};

use deslop_index::{
    gate_math::{shingles, NEWLINE, SHINGLE_BYTES},
    recovery_index::{
        extract_member_keys, GroupSummary, LeafKind, LeafSummary, MemberKeys, MemberSummary,
    },
};

use super::{
    frontier::{leaf_bytes, member_content, MemberContent, Population},
    literal_bound::{carried_endpoint_text, heaviest_literal},
};
use crate::{ast::TreeSource, fingerprint::Fingerprint, state::FileId};

/// Minimum members per worker when sharding frontier resolution & key extraction.
const KEY_SHARD_MIN_MEMBERS: NonZeroUsize = match NonZeroUsize::new(64) {
    Some(floor) => floor,
    None => NonZeroUsize::MIN,
};
/// Members per claimed chunk during parallel frontier resolution & key extraction.
const KEY_CHUNK_MEMBERS: usize = 64;

/// Owned per-member intermediate facts built once in parallel before
/// [`GroupSummary::build`] and [`extract_member_keys`].
struct OwnedMember {
    /// Resolved content frontier (`None` when the member cannot resolve).
    content: Option<MemberContent>,
    /// Per-leaf sorted 8-byte shingles (empty unless single/multi-line literal `len >= 8`).
    leaf_shingles: Vec<Vec<u64>>,
    /// Whether this endpoint is carried by its heaviest literal.
    carries_endpoint: bool,
    /// Truncated blake3 hash of the carried endpoint text when readable.
    carried_text_hash: Option<u64>,
    /// Sorted 8-byte shingles of the carried endpoint text.
    carried_shingles: Vec<u64>,
}

/// Resolves every member in `members` and extracts its sound [`MemberKeys`]
/// against the group summary at `floor`, sharding across the Step 1 pool.
pub(crate) fn extract_recovery_member_keys<S: BuildHasher + Sync, L: BuildHasher + Sync>(
    members: &[usize],
    fingerprints: &[Fingerprint],
    trees: &dyn TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
    floor: f64,
) -> Result<Vec<MemberKeys>, crate::CoreError> {
    let workers = crate::shard::worker_count(members.len(), KEY_SHARD_MIN_MEMBERS);
    let (chunks, _states) = crate::shard::map_chunks(
        members.chunks(KEY_CHUNK_MEMBERS),
        workers,
        || (),
        |(), chunk: &[usize]| {
            chunk
                .iter()
                .map(|&idx| resolve_owned_member(idx, fingerprints, trees, sources, languages))
                .collect::<Vec<OwnedMember>>()
        },
    )?;
    let owned: Vec<OwnedMember> = chunks.into_iter().flatten().collect();
    let summaries: Vec<MemberSummary<'_>> = owned
        .iter()
        .map(|item| to_summary(item, sources))
        .collect();
    let group = GroupSummary::build(&summaries);
    let (key_chunks, _states) = crate::shard::map_chunks(
        summaries.chunks(KEY_CHUNK_MEMBERS),
        workers,
        || (),
        |(), chunk: &[MemberSummary<'_>]| {
            chunk
                .iter()
                .map(|summary| extract_member_keys(summary, &group, floor))
                .collect::<Vec<MemberKeys>>()
        },
    )?;
    Ok(key_chunks.into_iter().flatten().collect())
}

/// Resolves one member's frontier, literal shingles, and carried-endpoint facts.
fn resolve_owned_member<S: BuildHasher, L: BuildHasher>(
    index: usize,
    fingerprints: &[Fingerprint],
    trees: &dyn TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
) -> OwnedMember {
    let Some(fingerprint) = fingerprints.get(index) else {
        return OwnedMember::unresolved();
    };
    let Some(content) = member_content(fingerprint, trees, sources, languages) else {
        return OwnedMember::unresolved();
    };
    let leaf_shingles = content
        .keys
        .iter()
        .enumerate()
        .map(|(pos, key)| {
            if key.population != Population::Literal {
                return Vec::new();
            }
            leaf_bytes(&content, pos, sources)
                .filter(|bytes| bytes.len() >= SHINGLE_BYTES)
                .map(shingles)
                .unwrap_or_default()
        })
        .collect();
    let carried_text = heaviest_literal(trees, fingerprint)
        .and_then(|literal| carried_endpoint_text(literal, sources));
    let carries_endpoint = carried_text.is_some();
    let carried_text_hash = carried_text.map(hash_bytes_u64);
    let carried_shingles = carried_text.map(shingles).unwrap_or_default();
    OwnedMember {
        content: Some(content),
        leaf_shingles,
        carries_endpoint,
        carried_text_hash,
        carried_shingles,
    }
}

impl OwnedMember {
    /// Sentinel for a member whose tree or source bytes did not resolve.
    const fn unresolved() -> Self {
        Self {
            content: None,
            leaf_shingles: Vec::new(),
            carries_endpoint: false,
            carried_text_hash: None,
            carried_shingles: Vec::new(),
        }
    }
}

/// Borrows a [`MemberSummary`] view over an [`OwnedMember`] and raw `sources`.
fn to_summary<'a, S: BuildHasher>(
    owned: &'a OwnedMember,
    sources: &'a HashMap<FileId, Vec<u8>, S>,
) -> MemberSummary<'a> {
    let leaves = owned.content.as_ref().map(|content| {
        content
            .keys
            .iter()
            .enumerate()
            .map(|(pos, key)| {
                let bytes = leaf_bytes(content, pos, sources).unwrap_or_default();
                let kind = to_leaf_kind(key.population);
                let leaf_shingles = owned
                    .leaf_shingles
                    .get(pos)
                    .map_or(&[][..], Vec::as_slice);
                LeafSummary {
                    kind,
                    key: key.key,
                    literal_group: key.literal_group,
                    bytes,
                    is_multiline_literal: kind == LeafKind::Literal && bytes.contains(&NEWLINE),
                    shingles: leaf_shingles,
                }
            })
            .collect()
    });
    MemberSummary {
        leaves,
        carries_endpoint: owned.carries_endpoint,
        carried_text_hash: owned.carried_text_hash,
        carried_shingles: &owned.carried_shingles,
    }
}

/// Maps `deslop-core` [`Population`] to `deslop-index` [`LeafKind`].
const fn to_leaf_kind(population: Population) -> LeafKind {
    match population {
        Population::Identifier => LeafKind::Identifier,
        Population::Literal => LeafKind::Literal,
        Population::Operator => LeafKind::Operator,
    }
}

/// First eight little-endian bytes of blake3 for carried-endpoint exact matching.
fn hash_bytes_u64(bytes: &[u8]) -> u64 {
    let digest = blake3::hash(bytes);
    let mut prefix = [0_u8; 8];
    for (slot, byte) in prefix.iter_mut().zip(digest.as_bytes().iter()) {
        *slot = *byte;
    }
    u64::from_le_bytes(prefix)
}

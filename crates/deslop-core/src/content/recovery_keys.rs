//! Witness-tied recovery key extraction from real resolved content frontiers
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
//!
//! Lives inside `content/` so [`super::frontier::MemberContent`],
//! [`super::frontier::Population`], and [`super::literal_bound::HeaviestLiteral`]
//! remain encapsulated; exposes one parallel entry point that runs on the
//! persistent Step 1 worker pool (`crate::shard::map_chunks`).

use std::{collections::HashMap, hash::BuildHasher, num::NonZeroUsize, sync::Arc};

use deslop_index::{
    gate_math::{shingles, NEWLINE, SHINGLE_BYTES},
    recovery_index::{
        extract_member_keys, GroupSummary, LeafKind, LeafSummary, MemberKeys, MemberSummary,
    },
};

use super::{
    cache::ContentPair,
    frontier::{leaf_bytes, member_content, MemberContent, Population},
    literal_bound::{carried_endpoint_text, heaviest_literal, HeaviestLiteral},
};
use crate::{ast::TreeSource, fingerprint::Fingerprint, state::FileId};

/// Minimum members per worker when sharding frontier resolution & key extraction.
const KEY_SHARD_MIN_MEMBERS: NonZeroUsize = match NonZeroUsize::new(64) {
    Some(floor) => floor,
    None => NonZeroUsize::MIN,
};
/// Members per claimed chunk during parallel frontier resolution & key extraction.
const KEY_CHUNK_MEMBERS: usize = 64;

/// Pre-resolved per-member content facts kept alive for [`crate::pair::content_gate::GroupGate`]
/// so indexed recovery never re-walks tree-sitter ASTs or evicts `ContentMeasurer`.
pub(crate) struct ResolvedMember {
    /// Pre-resolved content frontier (`None` when the member did not resolve).
    content: Option<Arc<MemberContent>>,
    /// Pre-resolved heaviest literal for the literal-bound gate.
    pub(crate) heaviest: Option<HeaviestLiteral>,
    /// Pre-computed sorted 8-byte shingles of the carried endpoint text.
    pub(crate) carried_shingles: Vec<u64>,
}

impl ResolvedMember {
    /// Builds a [`ContentPair`] from two pre-resolved recovery members without
    /// exposing [`MemberContent`] outside `content/`.
    pub(crate) fn pair(left: Option<&Self>, right: Option<&Self>) -> ContentPair {
        ContentPair::from_resolved(
            left.and_then(|member| member.content.clone()),
            right.and_then(|member| member.content.clone()),
        )
    }
}

/// Complete pre-resolved recovery group: sound index keys + per-member gate facts.
pub(crate) struct ResolvedRecoveryGroup {
    /// Sound witness keys per member (`1:1` with `members`).
    pub(crate) keys: Vec<MemberKeys>,
    /// Pre-resolved content + literal-bound facts per member (`1:1` with `keys`).
    pub(crate) members: Vec<ResolvedMember>,
}

/// Owned per-member intermediate facts built once before [`GroupSummary::build`].
struct OwnedMember {
    /// Pre-resolved content frontier (`None` when the member cannot resolve).
    content: Option<Arc<MemberContent>>,
    /// Pre-resolved heaviest literal (`None` when unresolved or literal-free).
    heaviest: Option<HeaviestLiteral>,
    /// Per-leaf sorted 8-byte shingles (empty unless literal with `len >= 8`).
    leaf_shingles: Vec<Vec<u64>>,
    /// Whether this endpoint is carried by its heaviest literal.
    carries_endpoint: bool,
    /// Truncated blake3 hash of the carried endpoint text when readable.
    carried_text_hash: Option<u64>,
    /// Sorted 8-byte shingles of the carried endpoint text.
    carried_shingles: Vec<u64>,
}

/// Resolves every member in `members` and extracts its sound [`MemberKeys`] plus
/// pre-resolved [`ResolvedMember`] gate inputs. When `parallel` is true, shards
/// across the Step 1 pool; when false (already inside a pool worker), runs inline.
pub(crate) fn extract_recovery_group<S: BuildHasher + Sync, L: BuildHasher + Sync>(
    members: &[usize],
    fingerprints: &[Fingerprint],
    trees: &dyn TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
    floor: f64,
    parallel: bool,
) -> Result<ResolvedRecoveryGroup, crate::CoreError> {
    let owned = resolve_all_members(members, fingerprints, trees, sources, languages, parallel)?;
    let summaries: Vec<MemberSummary<'_>> =
        owned.iter().map(|item| to_summary(item, sources)).collect();
    let group = GroupSummary::build(&summaries);
    let keys = extract_all_keys(&summaries, &group, floor, parallel)?;
    let resolved = owned
        .into_iter()
        .map(|item| ResolvedMember {
            content: item.content,
            heaviest: item.heaviest,
            carried_shingles: item.carried_shingles,
        })
        .collect();
    Ok(ResolvedRecoveryGroup {
        keys,
        members: resolved,
    })
}

/// Resolves every member in `members`, optionally sharding across the Step 1 pool.
fn resolve_all_members<S: BuildHasher + Sync, L: BuildHasher + Sync>(
    members: &[usize],
    fingerprints: &[Fingerprint],
    trees: &dyn TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
    parallel: bool,
) -> Result<Vec<OwnedMember>, crate::CoreError> {
    if !parallel {
        return Ok(members
            .iter()
            .map(|&idx| resolve_owned_member(idx, fingerprints, trees, sources, languages))
            .collect());
    }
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
    Ok(chunks.into_iter().flatten().collect())
}

/// Extracts sound keys for every member summary, optionally sharding on the pool.
fn extract_all_keys(
    summaries: &[MemberSummary<'_>],
    group: &GroupSummary,
    floor: f64,
    parallel: bool,
) -> Result<Vec<MemberKeys>, crate::CoreError> {
    if !parallel {
        return Ok(summaries
            .iter()
            .map(|summary| extract_member_keys(summary, group, floor))
            .collect());
    }
    let workers = crate::shard::worker_count(summaries.len(), KEY_SHARD_MIN_MEMBERS);
    let (chunks, _states) = crate::shard::map_chunks(
        summaries.chunks(KEY_CHUNK_MEMBERS),
        workers,
        || (),
        |(), chunk: &[MemberSummary<'_>]| {
            chunk
                .iter()
                .map(|summary| extract_member_keys(summary, group, floor))
                .collect::<Vec<MemberKeys>>()
        },
    )?;
    Ok(chunks.into_iter().flatten().collect())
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
                .map_or_default(shingles)
        })
        .collect();
    let heaviest = heaviest_literal(trees, fingerprint);
    let carried_text = heaviest.and_then(|literal| carried_endpoint_text(literal, sources));
    let carries_endpoint = carried_text.is_some();
    let carried_text_hash = carried_text.map(hash_bytes_u64);
    let carried_shingles = carried_text.map_or_default(shingles);
    OwnedMember {
        content: Some(Arc::new(content)),
        heaviest,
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
            heaviest: None,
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
    let leaves = owned.content.as_deref().map(|content| {
        content
            .keys
            .iter()
            .enumerate()
            .map(|(pos, key)| {
                let bytes = leaf_bytes(content, pos, sources).unwrap_or_default();
                let kind = to_leaf_kind(key.population);
                let leaf_shingles = owned.leaf_shingles.get(pos).map_or(&[][..], Vec::as_slice);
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

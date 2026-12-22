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
        extract_member_keys, extract_member_keys_incremental, GroupSummary, LeafKind, LeafSummary,
        MemberKeys, MemberSummary,
    },
};

use super::{
    frontier::{member_frontier_keys, truncated_hash, LeafKey, Population},
    literal_bound::{carried_endpoint_text, heaviest_literal},
};
use crate::{
    ast::{ByteRange, TreeSource},
    fingerprint::Fingerprint,
    state::FileId,
};

/// Minimum members per worker when sharding frontier resolution & key extraction.
const KEY_SHARD_MIN_MEMBERS: NonZeroUsize = crate::shard::floor(64);
/// Members per claimed chunk during parallel frontier resolution & key extraction.
const KEY_CHUNK_MEMBERS: usize = 64;

/// Ephemeral per-member intermediate facts dropped as soon as
/// [`extract_recovery_keys`] returns (skips `external_calls` and retains no
/// `MemberContent` across the recovery walk).
struct OwnedMember {
    /// File owning `ranges` (`None` when the member did not resolve).
    file: Option<FileId>,
    /// Collapsed frontier leaf keys (empty when unresolved).
    keys: Vec<LeafKey>,
    /// Source byte ranges 1:1 with `keys`.
    ranges: Vec<ByteRange>,
    /// Per-leaf sorted 8-byte shingles (empty unless literal with `len >= 8`).
    leaf_shingles: Vec<Vec<u64>>,
    /// Whether this endpoint is carried by its heaviest literal.
    carries_endpoint: bool,
    /// Truncated blake3 hash of the carried endpoint text when readable.
    carried_text_hash: Option<u64>,
    /// Sorted 8-byte shingles of the carried endpoint text.
    carried_shingles: Vec<u64>,
}

/// Resolves every member in `members`, builds the group summary, extracts its
/// sound [`MemberKeys`], and drops all intermediate frontiers before returning.
/// When `parallel` is true, shards across the Step 1 pool; when false, runs inline.
pub(crate) fn extract_recovery_keys_with_summary<S: BuildHasher + Sync, L: BuildHasher + Sync>(
    members: &[usize],
    fingerprints: &[Fingerprint],
    trees: &dyn TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
    floor: f64,
    parallel: bool,
) -> Result<(GroupSummary, Vec<MemberKeys>), crate::CoreError> {
    let owned = resolve_all_members(members, fingerprints, trees, sources, languages, parallel)?;
    let summaries: Vec<MemberSummary<'_>> =
        owned.iter().map(|item| to_summary(item, sources)).collect();
    let group = GroupSummary::build(&summaries);
    let keys = extract_all_keys(&summaries, &group, floor, parallel)?;
    Ok((group, keys))
}

/// Resolves only `unsettled` members against a cached [`GroupSummary`],
/// returning `None` if any member violates the summary's invariants so the
/// caller falls back to a full group walk
/// ([PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY]).
pub(crate) fn extract_incremental_recovery_keys<S: BuildHasher, L: BuildHasher>(
    unsettled: &[usize],
    group: &GroupSummary,
    fingerprints: &[Fingerprint],
    trees: &dyn TreeSource,
    sources: &HashMap<FileId, Vec<u8>, S>,
    languages: &HashMap<FileId, &'static str, L>,
    floor: f64,
) -> Option<Vec<(usize, MemberKeys)>> {
    let owned: Vec<OwnedMember> = unsettled
        .iter()
        .map(|&idx| resolve_owned_member(idx, fingerprints, trees, sources, languages))
        .collect();
    let summaries: Vec<MemberSummary<'_>> =
        owned.iter().map(|item| to_summary(item, sources)).collect();
    if !summaries
        .iter()
        .all(|summary| group.compatible_with(summary))
    {
        return None;
    }
    let keys = unsettled
        .iter()
        .copied()
        .zip(&summaries)
        .map(|(fp, summary)| (fp, extract_member_keys_incremental(summary, group, floor)))
        .collect();
    Some(keys)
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
    let Some((keys, ranges)) = member_frontier_keys(fingerprint, trees, sources, languages) else {
        return OwnedMember::unresolved();
    };
    let source = sources.get(&fingerprint.file_id).map(Vec::as_slice);
    let leaf_shingles = keys
        .iter()
        .zip(&ranges)
        .map(|(key, range)| {
            if key.population != Population::Literal {
                return Vec::new();
            }
            source
                .and_then(|bytes| bytes.get(range.start..range.end))
                .filter(|bytes| bytes.len() >= SHINGLE_BYTES)
                .map_or_default(shingles)
        })
        .collect();
    let heaviest = heaviest_literal(trees, fingerprint);
    let carried_text = heaviest.and_then(|literal| carried_endpoint_text(literal, sources));
    let carries_endpoint = carried_text.is_some();
    let carried_text_hash = carried_text.map(truncated_hash);
    let carried_shingles = carried_text.map_or_default(shingles);
    OwnedMember {
        file: Some(fingerprint.file_id),
        keys,
        ranges,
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
            file: None,
            keys: Vec::new(),
            ranges: Vec::new(),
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
    let leaves = owned.file.map(|file_id| {
        let source = sources.get(&file_id).map(Vec::as_slice);
        owned
            .keys
            .iter()
            .zip(&owned.ranges)
            .enumerate()
            .map(|(pos, (key, range))| {
                let bytes = source
                    .and_then(|src| src.get(range.start..range.end))
                    .unwrap_or_default();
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

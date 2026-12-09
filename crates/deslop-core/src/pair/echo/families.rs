//! [FUSED-SHARED-SUBTREE-SAME-FILE] [FUSED-SHARED-SUBTREE-INDEX] Exact copies
//! grouped by family, so any two declarations can ask what they both hold.
//!
//! Candidate enumeration pairs each Merkle family as a star: every copy
//! beside the first, never two later copies with each other. Two drifted
//! methods whose shared statements also appear in an earlier sibling then
//! hold no exact pair between them, and read as sharing nothing. Merkle
//! equality is transitive, so every copy a proved pair names belongs to its
//! hash's family, and two endpoints share an interior when each encloses a
//! member of the same family.
//!
//! A member is its byte range *and* its hash: a grammar wrapper and its child
//! can span one byte range (Go's `expression_list` around a `call_expression`)
//! and belong to different families, so both are kept.

use std::collections::HashMap;

use super::range_index::RangeIndex;
use crate::{ast::ByteRange, fingerprint::Fingerprint, state::FileId};

/// One family member's hash and node count.
type Member = ([u8; 32], usize);

/// Bits packed into each word of the endpoint deduplication bitset.
const WORD_BITS: usize = 64;

/// Every endpoint of a proved exact pair, per file, ordered by range.
pub(super) struct CopyFamilies {
    /// Members by file, answered by range ([FUSED-SHARED-SUBTREE-INDEX]).
    by_file: HashMap<FileId, RangeIndex<Member>>,
}

impl CopyFamilies {
    /// An empty index for callers that only ask `claimed_nodes` / `wraps_within`.
    pub(super) fn empty() -> Self {
        Self {
            by_file: HashMap::new(),
        }
    }

    /// Indexes both endpoints of every exact pair, each `(range, hash)` once,
    /// using a compact fingerprint-index bitset instead of a whole-corpus hash set.
    pub(super) fn new(
        exact: impl Iterator<Item = (usize, usize)>,
        fingerprints: &[Fingerprint],
    ) -> Self {
        let mut seen = vec![0_u64; fingerprints.len().div_ceil(WORD_BITS)];
        let mut members: HashMap<FileId, Vec<(ByteRange, Member)>> = HashMap::new();
        for index in exact.flat_map(|(left, right)| [left, right]) {
            if !mark_seen(&mut seen, index) {
                continue;
            }
            if let Some(print) = fingerprints.get(index) {
                members
                    .entry(print.file_id)
                    .or_default()
                    .push((print.byte_range, (print.hash, print.node_count)));
            }
        }
        Self {
            by_file: members
                .into_iter()
                .map(|(file, entries)| (file, deduped_range_index(entries)))
                .collect(),
        }
    }

    /// Nodes of the largest family with a member inside each endpoint,
    /// other than the two endpoints themselves; `0` when they share none.
    pub(super) fn enclosed_nodes(&self, left: &Fingerprint, right: &Fingerprint) -> usize {
        let mut left_in = self.inside(left);
        let Some((first_range, (first_hash, _))) = left_in.next() else {
            return 0;
        };
        let mut right_in = self.inside(right).peekable();
        if right_in.peek().is_none() {
            return 0;
        }
        let Some(second) = left_in.next() else {
            let left_strict = *first_range != left.byte_range;
            return right_in
                .filter(|(range, (hash, _))| {
                    hash == first_hash && (left_strict || *range != right.byte_range)
                })
                .map(|(_, (_, nodes))| *nodes)
                .max()
                .unwrap_or(0);
        };
        let mut held = HashMap::<[u8; 32], bool>::new();
        record_left(&mut held, left.byte_range, first_range, *first_hash);
        record_left(&mut held, left.byte_range, &second.0, second.1 .0);
        for (range, (hash, _)) in left_in {
            record_left(&mut held, left.byte_range, range, *hash);
        }
        max_shared_nodes(right_in, right.byte_range, &held)
    }

    /// The members lying inside one endpoint.
    fn inside<'a>(
        &'a self,
        endpoint: &'a Fingerprint,
    ) -> impl Iterator<Item = &'a (ByteRange, Member)> + 'a {
        self.by_file
            .get(&endpoint.file_id)
            .into_iter()
            .flat_map(move |members| members.related(endpoint.byte_range))
            .filter(move |(range, _)| endpoint.byte_range.covers(*range))
    }
}

/// Marks `index` in `seen`, returning `true` the first time it appears.
fn mark_seen(seen: &mut [u64], index: usize) -> bool {
    let Some(word) = seen.get_mut(index / WORD_BITS) else {
        return false;
    };
    let bit = 1_u64 << (index % WORD_BITS);
    let fresh = (*word & bit) == 0;
    *word |= bit;
    fresh
}

/// Sorts one file's members by `(start, end, hash)`, drops exact duplicates,
/// shrinks excess capacity, and builds its [`RangeIndex`] in one pass.
fn deduped_range_index(mut entries: Vec<(ByteRange, Member)>) -> RangeIndex<Member> {
    entries.sort_unstable_by_key(|(range, (hash, _))| (range.start, range.end, *hash));
    entries.dedup_by(|later, earlier| later.0 == earlier.0 && later.1 .0 == earlier.1 .0);
    entries.shrink_to_fit();
    RangeIndex::from_sorted(entries)
}

/// Records whether `hash` appears strictly inside `left_range`.
fn record_left(
    held: &mut HashMap<[u8; 32], bool>,
    left_range: ByteRange,
    range: &ByteRange,
    hash: [u8; 32],
) {
    *held.entry(hash).or_default() |= *range != left_range;
}

/// Largest shared family node count on `right`, excluding the two endpoints themselves.
fn max_shared_nodes<'a>(
    right_in: impl Iterator<Item = &'a (ByteRange, Member)>,
    right_range: ByteRange,
    held: &HashMap<[u8; 32], bool>,
) -> usize {
    right_in
        .filter(|(range, (hash, _))| {
            held.get(hash)
                .is_some_and(|interior| *interior || *range != right_range)
        })
        .map(|(_, (_, nodes))| *nodes)
        .max()
        .unwrap_or(0)
}

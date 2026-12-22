//! Sound witness-tied key extraction for every content-gate route of a
//! same-hash recovery pair ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).

use super::summary::{mix_u64, rarest_shingle_prefix, LengthStats, FNV_OFFSET};
pub use super::summary::{GroupSummary, LeafKind, LeafSummary, MemberSummary};
use crate::{
    fnv::sort_small_or_std,
    gate_math::{
        contains_at_symbol_boundary, max_disagreements, min_anchor_count_for_floor,
        prefix_len_for_jaccard, sibling_boundary_witnesses,
    },
};

/// Upper bound on pairwise sibling-key emission when `min_anchor_count_for_floor`
/// is unreachable or a varying identifier slot has mixed populations.
const MAX_PAIRWISE_FALLBACK_IDS: usize = 16;

/// Witness-tied index key emitted by [`extract_member_keys`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RecoveryKey {
    /// Exact full-frontier hash (`ExactFrontier` route).
    ExactFrontier(u64),
    /// Zero authored keys (`key_set_jaccard` empty-union `1.0` route).
    EmptyAuthored,
    /// Cross-length Jaccard prefix leaf hash (`prefix_filter_ordered_asym`).
    CrossLengthAuthored(u64),
    /// Uncarried majority bucket for frontier length `P` (symmetric for
    /// uncarried-uncarried; asymmetric `prefix`/`full` for carried-uncarried).
    UncarriedMajority(usize),
    /// Carried endpoint exact text hash when majority bucket applies.
    CarriedExact(u64),
    /// Carried endpoint 8-byte shingle prefix when majority bucket applies.
    CarriedShingle(u64),
    /// Exact `(kind, key)` leaf digest at aligned varying position `pos`.
    PosKey {
        /// Frontier position index.
        pos: u32,
        /// Leaf content digest (`LeafSummary::content_digest`).
        digest: u64,
    },
    /// 8-byte literal shingle prefix at aligned varying literal position `pos`.
    PosLiteralShingle {
        /// Frontier position index.
        pos: u32,
        /// Sorted 8-byte shingle value.
        shingle: u64,
    },
    /// Repeated identifier substitution (`leaves[first].key == leaves[second].key`).
    RepeatId {
        /// Lower identifier position.
        first: u32,
        /// Higher identifier position.
        second: u32,
    },
    /// Literal echo (`leaves[id_pos]` bytes occur at symbol boundary in `leaves[lit_pos]`).
    EchoPair {
        /// Identifier position.
        id_pos: u32,
        /// Literal position.
        lit_pos: u32,
    },
    /// Transformation-sibling boundary witness for a pair of varying identifier slots.
    SiblingBoundary {
        /// Lower identifier position.
        first: u32,
        /// Higher identifier position.
        second: u32,
        /// Signed byte-length difference `len(first) - len(second)`.
        len_diff: i64,
        /// Boundary selector (`0..=3`: first-start, first-end, second-start, second-end).
        side: u8,
        /// Boundary byte value.
        byte: u8,
    },
    /// A half-identity anchor split by one bit of the member's
    /// identifier-vector class rank
    /// ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-CLASS-SPLIT]).
    ClassSplit {
        /// Bit index of the class rank.
        bit: u32,
        /// Digest of the split anchor key.
        anchor: u64,
    },
    /// Low-cardinality half-identity anchor `(pos, digest)` conjoined with a
    /// corroboration witness over non-equivalent varying identifier slots.
    HalfIdCorroborated {
        /// Unchanged identifier position from the half-identity pigeonhole set.
        pos: u32,
        /// Content digest at `pos`.
        digest: u64,
        /// Corroboration witness kind (`0=RepeatId`, `1=EchoPair`, `2=SiblingBoundary`).
        kind: u8,
        /// First witness position (`first` or `id_pos`).
        first: u32,
        /// Second witness position (`second` or `lit_pos`).
        second: u32,
        /// Signed length difference for `SiblingBoundary` (`0` otherwise).
        len_diff: i64,
        /// Boundary selector for `SiblingBoundary` (`0` otherwise).
        side: u8,
        /// Boundary byte for `SiblingBoundary` (`0` otherwise).
        byte: u8,
    },
}

/// Extracted index keys for one member, split into symmetric and asymmetric
/// (`prefix` / `full`) tables.
#[derive(Debug, Default, Clone)]
pub struct MemberKeys {
    /// True when the member's frontier failed to resolve (never probes or welds).
    pub is_unresolved: bool,
    /// Symmetric keys (probed and inserted in `symmetric`).
    pub symmetric: Vec<RecoveryKey>,
    /// Prefix keys (probe `full`, insert in `prefix`).
    pub prefix: Vec<RecoveryKey>,
    /// Full keys (probe `prefix`, insert in `full`).
    pub full: Vec<RecoveryKey>,
}

#[cfg(any(test, kani))]
impl MemberKeys {
    /// True when the two members intersect across `symmetric`,
    /// `prefix -> full`, or `full -> prefix`.
    pub(super) fn intersects(&self, other: &Self) -> bool {
        let overlaps = |lhs: &[RecoveryKey], rhs: &[RecoveryKey]| {
            lhs.iter().any(|key| rhs.binary_search(key).is_ok())
        };
        overlaps(&self.symmetric, &other.symmetric)
            || overlaps(&self.prefix, &other.full)
            || overlaps(&self.full, &other.prefix)
    }
}

/// Extracts all sound witness keys for `member` against `group` at `floor`.
#[must_use]
pub fn extract_member_keys(
    member: &MemberSummary<'_>,
    group: &GroupSummary,
    floor: f64,
) -> MemberKeys {
    extract_member_keys_with(member, group, floor, false)
}

/// Like [`extract_member_keys`] for an arriving member scored against a cached
/// [`GroupSummary`] ([PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY]).
#[must_use]
pub fn extract_member_keys_incremental(
    member: &MemberSummary<'_>,
    group: &GroupSummary,
    floor: f64,
) -> MemberKeys {
    extract_member_keys_with(member, group, floor, true)
}

/// Shared context for one member's key extraction.
struct ExtractCtx<'a> {
    /// Member being indexed.
    member: &'a MemberSummary<'a>,
    /// Resolved leaf frontier of `member`.
    leaves: &'a [LeafSummary<'a>],
    /// Group summary for this hash group.
    group: &'a GroupSummary,
    /// Per-length stats for `leaves.len()`.
    stats: &'a LengthStats,
    /// Content-support floor.
    floor: f64,
    /// Whether novel identifier vectors use incremental class-split filing.
    incremental: bool,
}

/// Shared key-extraction driver parameterized by incremental class-split mode.
fn extract_member_keys_with(
    member: &MemberSummary<'_>,
    group: &GroupSummary,
    floor: f64,
    incremental: bool,
) -> MemberKeys {
    let Some(leaves) = &member.leaves else {
        return MemberKeys {
            is_unresolved: true,
            ..MemberKeys::default()
        };
    };
    let mut out = MemberKeys::default();
    out.symmetric
        .push(RecoveryKey::ExactFrontier(hash_frontier(leaves)));
    if group.has_multiple_lengths {
        emit_cross_length_keys(leaves, floor, &mut out.symmetric);
    }
    if let Some(stats) = group.stats_for(leaves.len()) {
        let ctx = ExtractCtx {
            member,
            leaves,
            group,
            stats,
            floor,
            incremental,
        };
        emit_agreement_keys(member, leaves, group, stats, floor, &mut out);
        emit_rename_keys(&ctx, &mut out);
    }
    dedup_member_keys(&mut out);
    out
}

/// Emits cross-length `EmptyAuthored` / `CrossLengthAuthored` prefix keys.
fn emit_cross_length_keys(leaves: &[LeafSummary<'_>], floor: f64, out: &mut Vec<RecoveryKey>) {
    let mut authored: Vec<u64> = leaves
        .iter()
        .filter(|leaf| leaf.kind.is_authored())
        .map(LeafSummary::exact_digest)
        .collect();
    sort_small_or_std(&mut authored, Ord::cmp);
    authored.dedup();
    if authored.is_empty() {
        out.push(RecoveryKey::EmptyAuthored);
        return;
    }
    let keep = prefix_len_for_jaccard(authored.len(), floor);
    out.extend(
        authored
            .iter()
            .take(keep)
            .map(|&digest| RecoveryKey::CrossLengthAuthored(digest)),
    );
}

/// Emits sound positional-agreement keys (`d + 1` rarest non-multiline varying
/// positions, or majority bucket partitioned by carried text).
fn emit_agreement_keys(
    member: &MemberSummary<'_>,
    leaves: &[LeafSummary<'_>],
    group: &GroupSummary,
    stats: &LengthStats,
    floor: f64,
    out: &mut MemberKeys,
) {
    let need = max_disagreements(stats.max_authored, floor).saturating_add(1);
    let non_doc: Vec<usize> = stats
        .varying_by_rarity
        .iter()
        .copied()
        .filter(|&pos| {
            leaves
                .get(pos)
                .is_some_and(|leaf| !leaf.is_multiline_literal)
        })
        .collect();
    if stats.has_any_multiline_varying {
        for &pos in &stats.varying_by_rarity {
            emit_position_match_keys(pos, leaves, stats, floor, &mut out.full);
        }
    }
    if non_doc.len() < need {
        emit_majority_keys(member, leaves.len(), group, floor, out);
        return;
    }
    let target = if stats.has_any_multiline_varying {
        &mut out.prefix
    } else {
        &mut out.symmetric
    };
    for &pos in non_doc.iter().take(need) {
        emit_position_match_keys(pos, leaves, stats, floor, target);
    }
}

/// Emits sound rename-consistency and consistent-rename keys.
fn emit_rename_keys(ctx: &ExtractCtx<'_>, out: &mut MemberKeys) {
    let min_anchors = min_anchor_count_for_floor(ctx.floor);
    if let Some(min_anchors) = min_anchors {
        if ctx.stats.const_authored >= min_anchors {
            emit_majority_keys(ctx.member, ctx.leaves.len(), ctx.group, ctx.floor, out);
            return;
        }
        if ctx.stats.max_authored >= min_anchors {
            let take = ctx
                .stats
                .max_authored
                .saturating_sub(min_anchors)
                .saturating_add(1);
            if ctx.stats.needs_varying_literal_for_rename() {
                emit_pos_keys_only(
                    &ctx.stats.varying_by_rarity,
                    take,
                    ctx.leaves,
                    &mut out.symmetric,
                );
                emit_varying_literal_affirm_keys(ctx.leaves, ctx.stats, &mut out.symmetric);
            } else {
                for &pos in ctx.stats.varying_by_rarity.iter().take(take) {
                    emit_position_anchor_keys(pos, ctx.leaves, ctx.stats, &mut out.symmetric);
                }
            }
        }
    }
    emit_consistent_rename_keys(ctx, min_anchors, out);
}

/// Emits sound `consistent_rename` keys (half-identity pigeonhole when
/// `v_id > const_identifiers` with uniform identifier populations; otherwise
/// corroboration keys over `varying_ids_by_rarity`).
fn emit_consistent_rename_keys(
    ctx: &ExtractCtx<'_>,
    min_anchors: Option<usize>,
    out: &mut MemberKeys,
) {
    let v_id = ctx.stats.varying_ids_by_rarity.len();
    if v_id == 0 {
        return;
    }
    if !ctx.stats.has_mixed_pop_at_id && v_id > ctx.stats.const_identifiers {
        let mut anchors = Vec::new();
        emit_half_identity_keys(ctx.leaves, ctx.stats, v_id, &mut anchors);
        if ctx.incremental {
            ctx.stats.id_classes.file_anchors_incremental(
                ctx.leaves,
                &ctx.stats.varying_ids_by_rarity,
                anchors,
                out,
            );
        } else {
            ctx.stats.id_classes.file_anchors(
                ctx.leaves,
                &ctx.stats.varying_ids_by_rarity,
                anchors,
                out,
            );
        }
        return;
    }
    let small_cap = min_anchors.map_or(MAX_PAIRWISE_FALLBACK_IDS, |n| n.saturating_sub(1));
    if v_id <= small_cap {
        emit_small_rename_corroboration_keys(ctx.leaves, ctx.stats, &mut out.symmetric);
    } else {
        emit_majority_keys(ctx.member, ctx.leaves.len(), ctx.group, ctx.floor, out);
    }
}

/// Emits half-identity keys for the `v_id - ceil((v_id - const_ids) / 2) + 1`
/// rarest varying identifier slots, conjoining low-cardinality anchors with
/// corroboration witnesses over non-equivalent identifier columns.
fn emit_half_identity_keys(
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    v_id: usize,
    out: &mut Vec<RecoveryKey>,
) {
    let min_matched = v_id
        .saturating_sub(stats.const_identifiers)
        .saturating_add(1)
        / 2;
    let take = v_id.saturating_sub(min_matched).saturating_add(1);
    let can_conjoin = v_id <= MAX_PAIRWISE_FALLBACK_IDS;
    for (slot_idx, &pos) in stats.varying_ids_by_rarity.iter().enumerate().take(take) {
        let Some(leaf) = leaves.get(pos) else {
            continue;
        };
        let low_card = stats
            .varying_id_low_card
            .get(slot_idx)
            .copied()
            .unwrap_or(false);
        if can_conjoin && low_card {
            let u_class = stats
                .varying_id_class
                .get(slot_idx)
                .copied()
                .unwrap_or(slot_idx);
            emit_half_id_corroborated(
                pos_u32(pos),
                leaf.content_digest(),
                u_class,
                leaves,
                stats,
                out,
            );
        } else {
            out.push(pos_key(pos, leaf));
        }
    }
}

/// Emits `HalfIdCorroborated` keys pairing anchor `(anchor_pos, anchor_digest)`
/// with every corroboration witness whose substituted slots are not column-equal
/// to `anchor_class`.
fn emit_half_id_corroborated(
    anchor_pos: u32,
    anchor_digest: u64,
    anchor_class: usize,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    out: &mut Vec<RecoveryKey>,
) {
    let mut witnesses = Vec::new();
    let ids = &stats.varying_ids_by_rarity;
    for (idx_a, &p1) in ids.iter().enumerate() {
        if stats.varying_id_class.get(idx_a).copied() == Some(anchor_class) {
            continue;
        }
        let Some(l1) = leaves
            .get(p1)
            .filter(|leaf| leaf.kind == LeafKind::Identifier)
        else {
            continue;
        };
        emit_id_echo_keys(pos_u32(p1), l1, leaves, stats, &mut witnesses);
        for (offset, &p2) in ids.iter().skip(idx_a.saturating_add(1)).enumerate() {
            let idx_b = idx_a.saturating_add(1).saturating_add(offset);
            if stats.varying_id_class.get(idx_b).copied() == Some(anchor_class) {
                continue;
            }
            if let Some(l2) = leaves
                .get(p2)
                .filter(|leaf| leaf.kind == LeafKind::Identifier)
            {
                emit_id_pair_corroboration(p1, l1, p2, l2, &mut witnesses);
            }
        }
    }
    for witness in witnesses {
        if let Some(key) = wrap_half_id_witness(anchor_pos, anchor_digest, witness) {
            out.push(key);
        }
    }
}

/// Wraps one corroboration [`RecoveryKey`] into [`RecoveryKey::HalfIdCorroborated`].
const fn wrap_half_id_witness(pos: u32, digest: u64, witness: RecoveryKey) -> Option<RecoveryKey> {
    let (kind, first, second, len_diff, side, byte) = match witness {
        RecoveryKey::RepeatId { first, second } => (0, first, second, 0, 0, 0),
        RecoveryKey::EchoPair { id_pos, lit_pos } => (1, id_pos, lit_pos, 0, 0, 0),
        RecoveryKey::SiblingBoundary {
            first,
            second,
            len_diff,
            side,
            byte,
        } => (2, first, second, len_diff, side, byte),
        _ => return None,
    };
    Some(RecoveryKey::HalfIdCorroborated {
        pos,
        digest,
        kind,
        first,
        second,
        len_diff,
        side,
        byte,
    })
}

/// Emits exact `PosKey` entries for the first `take` positions of `positions`.
fn emit_pos_keys_only(
    positions: &[usize],
    take: usize,
    leaves: &[LeafSummary<'_>],
    out: &mut Vec<RecoveryKey>,
) {
    for &pos in positions.iter().take(take) {
        if let Some(leaf) = leaves.get(pos) {
            out.push(pos_key(pos, leaf));
        }
    }
}

/// Emits `PosKey` and `EchoPair` for every varying literal position so any
/// `rename_consistency` pair with `mapping.renames() == true` shares a key
/// without emitting `RepeatId`.
fn emit_varying_literal_affirm_keys(
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    out: &mut Vec<RecoveryKey>,
) {
    for &lit_pos in &stats.varying_lits {
        let Some(leaf) = leaves
            .get(lit_pos)
            .filter(|leaf| leaf.kind == LeafKind::Literal)
        else {
            continue;
        };
        let slot = pos_u32(lit_pos);
        out.push(pos_key(lit_pos, leaf));
        emit_literal_echo_keys(slot, leaf, leaves, stats, out);
    }
}

/// Emits majority-bucket keys partitioned by `carries_endpoint` so carried
/// endpoints differing in text never collide with each other.
fn emit_majority_keys(
    member: &MemberSummary<'_>,
    len: usize,
    group: &GroupSummary,
    floor: f64,
    out: &mut MemberKeys,
) {
    let Some(text_hash) = member
        .carries_endpoint
        .then_some(member.carried_text_hash)
        .flatten()
    else {
        out.symmetric.push(RecoveryKey::UncarriedMajority(len));
        out.full.push(RecoveryKey::UncarriedMajority(len));
        return;
    };
    out.prefix.push(RecoveryKey::UncarriedMajority(len));
    out.symmetric.push(RecoveryKey::CarriedExact(text_hash));
    let prefix = rarest_shingle_prefix(
        member.carried_shingles,
        Some(&group.carried_shingle_freq),
        floor,
    );
    out.symmetric
        .extend(prefix.into_iter().map(RecoveryKey::CarriedShingle));
}

/// Emits `PosKey` plus rarest-first `PosLiteralShingle` prefix for one position.
fn emit_position_match_keys(
    pos: usize,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    floor: f64,
    out: &mut Vec<RecoveryKey>,
) {
    let Some((slot, leaf)) = push_position_key(pos, leaves, out) else {
        return;
    };
    if leaf.kind == LeafKind::Literal && !leaf.shingles.is_empty() {
        let prefix = rarest_shingle_prefix(leaf.shingles, stats.shingle_freq_for(pos), floor);
        out.extend(
            prefix
                .into_iter()
                .map(|shingle| RecoveryKey::PosLiteralShingle { pos: slot, shingle }),
        );
    }
}

/// Emits all non-constant anchor witnesses touching `pos`.
fn emit_position_anchor_keys(
    pos: usize,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    out: &mut Vec<RecoveryKey>,
) {
    let Some((slot, leaf)) = push_position_key(pos, leaves, out) else {
        return;
    };
    if leaf.kind == LeafKind::Identifier {
        emit_id_repeat_keys(pos, leaf, leaves, stats, out);
        emit_id_echo_keys(slot, leaf, leaves, stats, out);
    } else if leaf.kind == LeafKind::Literal {
        emit_literal_echo_keys(slot, leaf, leaves, stats, out);
    }
}

/// Emits `RepeatId` keys for an identifier at `pos`.
fn emit_id_repeat_keys(
    pos: usize,
    leaf: &LeafSummary<'_>,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    out: &mut Vec<RecoveryKey>,
) {
    for &other in &stats.varying_ids_by_rarity {
        if other != pos
            && leaves
                .get(other)
                .is_some_and(|cand| cand.kind == LeafKind::Identifier && cand.key == leaf.key)
        {
            out.push(RecoveryKey::RepeatId {
                first: pos_u32(pos.min(other)),
                second: pos_u32(pos.max(other)),
            });
        }
    }
}

/// Emits `EchoPair` keys for an identifier at `slot`.
fn emit_id_echo_keys(
    slot: u32,
    leaf: &LeafSummary<'_>,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    out: &mut Vec<RecoveryKey>,
) {
    for &lit_pos in &stats.varying_lits {
        if leaves
            .get(lit_pos)
            .is_some_and(|lit| contains_at_symbol_boundary(lit.bytes, leaf.bytes))
        {
            out.push(RecoveryKey::EchoPair {
                id_pos: slot,
                lit_pos: pos_u32(lit_pos),
            });
        }
    }
}

/// Emits `EchoPair` keys for a literal at `slot`.
fn emit_literal_echo_keys(
    slot: u32,
    leaf: &LeafSummary<'_>,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    out: &mut Vec<RecoveryKey>,
) {
    for &id_pos in &stats.varying_ids_by_rarity {
        if leaves.get(id_pos).is_some_and(|id| {
            id.kind == LeafKind::Identifier && contains_at_symbol_boundary(leaf.bytes, id.bytes)
        }) {
            out.push(RecoveryKey::EchoPair {
                id_pos: pos_u32(id_pos),
                lit_pos: slot,
            });
        }
    }
}

/// Emits `RepeatId`, `EchoPair`, and `SiblingBoundary` keys over `varying_ids_by_rarity`.
fn emit_small_rename_corroboration_keys(
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    out: &mut Vec<RecoveryKey>,
) {
    let ids = &stats.varying_ids_by_rarity;
    for (idx_a, &p1) in ids.iter().enumerate() {
        let Some(l1) = leaves
            .get(p1)
            .filter(|leaf| leaf.kind == LeafKind::Identifier)
        else {
            continue;
        };
        emit_id_echo_keys(pos_u32(p1), l1, leaves, stats, out);
        for &p2 in ids.iter().skip(idx_a.saturating_add(1)) {
            if let Some(l2) = leaves
                .get(p2)
                .filter(|leaf| leaf.kind == LeafKind::Identifier)
            {
                emit_id_pair_corroboration(p1, l1, p2, l2, out);
            }
        }
    }
}

/// Emits `RepeatId` or `SiblingBoundary` keys for one pair of identifier slots.
fn emit_id_pair_corroboration(
    p1: usize,
    l1: &LeafSummary<'_>,
    p2: usize,
    l2: &LeafSummary<'_>,
    out: &mut Vec<RecoveryKey>,
) {
    let (lo, hi, lo_leaf, hi_leaf) = if p1 < p2 {
        (p1, p2, l1, l2)
    } else {
        (p2, p1, l2, l1)
    };
    let (first, second) = (pos_u32(lo), pos_u32(hi));
    if lo_leaf.key == hi_leaf.key {
        out.push(RecoveryKey::RepeatId { first, second });
        return;
    }
    let (len_diff, tags) = sibling_boundary_witnesses(lo_leaf.bytes, hi_leaf.bytes);
    out.extend(
        tags.into_iter()
            .flatten()
            .map(|(side, byte)| RecoveryKey::SiblingBoundary {
                first,
                second,
                len_diff,
                side,
                byte,
            }),
    );
}

/// Saturating `usize -> u32` conversion for frontier position tags.
fn pos_u32(pos: usize) -> u32 {
    u32::try_from(pos).unwrap_or(u32::MAX)
}

/// The [`RecoveryKey::PosKey`] of the leaf at frontier position `pos`.
fn pos_key(pos: usize, leaf: &LeafSummary<'_>) -> RecoveryKey {
    RecoveryKey::PosKey {
        pos: pos_u32(pos),
        digest: leaf.content_digest(),
    }
}

/// Pushes `pos`'s [`RecoveryKey::PosKey`] and yields the leaf there with
/// its slot; `None` when `pos` lies past the frontier.
fn push_position_key<'leaves, 'leaf>(
    pos: usize,
    leaves: &'leaves [LeafSummary<'leaf>],
    out: &mut Vec<RecoveryKey>,
) -> Option<(u32, &'leaves LeafSummary<'leaf>)> {
    let leaf = leaves.get(pos)?;
    let slot = pos_u32(pos);
    out.push(pos_key(pos, leaf));
    Some((slot, leaf))
}

/// Sorts and deduplicates all three key lists so no bucket is probed twice.
fn dedup_member_keys(out: &mut MemberKeys) {
    for list in [&mut out.symmetric, &mut out.prefix, &mut out.full] {
        sort_small_or_std(list, Ord::cmp);
        list.dedup();
    }
}

/// Hashes an entire frontier of leaves deterministically via FNV-1a.
fn hash_frontier(leaves: &[LeafSummary<'_>]) -> u64 {
    let start = mix_u64(FNV_OFFSET, u64::try_from(leaves.len()).unwrap_or(u64::MAX));
    leaves
        .iter()
        .fold(start, |state, leaf| mix_u64(state, leaf.exact_digest()))
}

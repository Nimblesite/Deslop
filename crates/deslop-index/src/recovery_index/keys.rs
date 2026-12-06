//! Sound witness-tied key extraction for every content-gate route of a
//! same-hash recovery pair ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).

use crate::{
    fnv::{sort_small_or_std, SmallMap, SmallSet},
    gate_math::{
        contains_at_symbol_boundary, max_disagreements, min_anchor_count_for_floor,
        prefix_len_for_jaccard, sibling_boundary_witnesses,
    },
};

/// FNV-1a 64-bit offset basis for deterministic leaf/frontier hashing.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime multiplier.
const FNV_PRIME: u64 = 0x0100_0000_01b3;
/// Cap on distinct-value counting when ranking varying positions by rarity.
const RARITY_SAMPLE_CAP: usize = 32;
/// Upper bound on pairwise sibling-key emission when `min_anchor_count_for_floor`
/// is unreachable or a varying identifier slot has mixed populations.
const MAX_PAIRWISE_FALLBACK_IDS: usize = 16;

/// Population tag of one collapsed frontier leaf.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LeafKind {
    /// Collapsed identifier position.
    Identifier,
    /// Collapsed literal position.
    Literal,
    /// Behaviour-bearing operator token.
    Operator,
}

impl LeafKind {
    /// True for authored content (`Identifier` or `Literal`).
    #[must_use]
    pub const fn is_authored(self) -> bool {
        matches!(self, Self::Identifier | Self::Literal)
    }

    /// Numeric discriminant for deterministic hashing.
    const fn tag(self) -> u64 {
        match self {
            Self::Identifier => 1,
            Self::Literal => 2,
            Self::Operator => 3,
        }
    }
}

/// Pre-resolved summary of one leaf in a member's content frontier.
#[derive(Debug, Clone)]
pub struct LeafSummary<'a> {
    /// Evidence population of this leaf.
    pub kind: LeafKind,
    /// Canonical leaf content key hash.
    pub key: u64,
    /// Optional composite-literal group tag.
    pub literal_group: Option<u32>,
    /// Raw source bytes of this leaf (empty if unavailable).
    pub bytes: &'a [u8],
    /// Whether this literal leaf contains `b'\n'` (embedded document candidate).
    pub is_multiline_literal: bool,
    /// Sorted, deduplicated 8-byte shingles of `bytes` when `Literal` and `len >= 8`.
    pub shingles: &'a [u64],
}

impl LeafSummary<'_> {
    /// Stable 64-bit digest combining `(kind, key)` without `literal_group`
    /// (matches `position_verdict` and `rename_mapping` byte equality).
    #[must_use]
    pub const fn content_digest(&self) -> u64 {
        mix_u64(mix_u64(FNV_OFFSET, self.kind.tag()), self.key)
    }

    /// Stable 64-bit digest combining `(kind, key, literal_group)` (matches
    /// `LeafKey` equality in `ExactFrontier` and `key_set_jaccard`).
    #[must_use]
    pub const fn exact_digest(&self) -> u64 {
        let group = match self.literal_group {
            Some(val) => {
                let [b0, b1, b2, b3] = val.to_le_bytes();
                u64::from_le_bytes([b0, b1, b2, b3, 0, 0, 0, 0]).wrapping_add(1)
            }
            None => 0_u64,
        };
        mix_u64(self.content_digest(), group)
    }
}

/// Pre-resolved summary of one recovery group member.
#[derive(Debug, Clone)]
pub struct MemberSummary<'a> {
    /// Ordered collapsed-leaf frontier; `None` when the endpoint did not resolve.
    pub leaves: Option<Vec<LeafSummary<'a>>>,
    /// Whether this endpoint is carried by its heaviest literal
    /// ([FUSED-CONTENT-GATE-LITERAL-BOUND]).
    pub carries_endpoint: bool,
    /// Hash of the carried endpoint's full source text when readable.
    pub carried_text_hash: Option<u64>,
    /// Sorted distinct 8-byte shingles of the carried endpoint's text.
    pub carried_shingles: &'a [u64],
}

/// Group-wide structural facts per frontier length `P` computed in one `O(N * P)`
/// pass before extracting individual member keys.
#[derive(Debug, Clone)]
pub struct GroupSummary {
    /// Whether the group holds more than one distinct resolved frontier length.
    pub has_multiple_lengths: bool,
    /// Per-length classification of constant vs varying positions.
    per_length: Vec<(usize, LengthStats)>,
}

/// Constant/varying position statistics for all members sharing frontier length `P`.
#[derive(Debug, Clone)]
struct LengthStats {
    /// Number of constant authored positions across all members of this length.
    const_authored: usize,
    /// Number of constant identifier positions across all members of this length.
    const_identifiers: usize,
    /// Number of positions that are authored in at least one member.
    max_authored: usize,
    /// Varying authored positions ordered from rarest (most distinct values) first.
    varying_by_rarity: Vec<usize>,
    /// Varying identifier positions ordered from rarest first.
    varying_ids_by_rarity: Vec<usize>,
    /// Varying literal positions (any member carries a literal there).
    varying_lits: Vec<usize>,
    /// True when any member has a multi-line literal at a varying slot.
    has_any_multiline_varying: bool,
    /// True when any varying identifier slot is non-identifier in some member.
    has_mixed_pop_at_id: bool,
}

impl GroupSummary {
    /// Summarizes all resolved members of one same-hash recovery group in one
    /// linear scan over their frontiers.
    #[must_use]
    pub fn build(members: &[MemberSummary<'_>]) -> Self {
        let mut by_len: SmallMap<usize, Vec<usize>> = SmallMap::default();
        let mut distinct_lens: Vec<usize> = Vec::new();
        for (idx, member) in members.iter().enumerate() {
            if let Some(leaves) = &member.leaves {
                let len = leaves.len();
                if by_len.get(&len).is_none() {
                    distinct_lens.push(len);
                }
                by_len.update_or_default(len, |indices| indices.push(idx));
            }
        }
        let has_multiple_lengths = distinct_lens.len() > 1;
        let per_length = distinct_lens
            .into_iter()
            .filter_map(|len| {
                by_len
                    .get(&len)
                    .map(|indices| (len, summarize_length(len, indices, members)))
            })
            .collect();
        Self {
            has_multiple_lengths,
            per_length,
        }
    }

    /// Looks up length statistics for frontier length `len`.
    fn stats_for(&self, len: usize) -> Option<&LengthStats> {
        self.per_length
            .iter()
            .find(|(stored, _)| *stored == len)
            .map(|(_, stats)| stats)
    }
}

/// Summary of one frontier column across all members of length `P`.
struct ColumnStats {
    /// Whether every member carries the exact same `(kind, key)` here.
    all_equal: bool,
    /// Population of the first member (used when `all_equal`).
    first_kind: Option<LeafKind>,
    /// True when at least one member has an authored leaf here.
    any_authored: bool,
    /// True when at least one member has an identifier leaf here.
    any_identifier: bool,
    /// True when every member has an identifier leaf here.
    all_identifier: bool,
    /// True when at least one member has a literal leaf here.
    any_literal: bool,
    /// True when at least one member has a multi-line literal leaf here.
    any_multiline: bool,
    /// Capped distinct content-digest count for rarity sorting.
    distinct_count: usize,
}

/// Summarizes one column `pos` across `indices`.
fn summarize_column(pos: usize, indices: &[usize], members: &[MemberSummary<'_>]) -> ColumnStats {
    let mut first: Option<(LeafKind, u64)> = None;
    let mut all_equal = true;
    let mut any_authored = false;
    let mut any_identifier = false;
    let mut all_identifier = true;
    let mut any_literal = false;
    let mut any_multiline = false;
    let mut distinct = SmallSet::default();
    let mut distinct_count = 0_usize;

    for &member_idx in indices {
        let Some(leaf) = members
            .get(member_idx)
            .and_then(|member| member.leaves.as_ref())
            .and_then(|leaves| leaves.get(pos))
        else {
            continue;
        };
        let digest = leaf.content_digest();
        any_authored |= leaf.kind.is_authored();
        any_identifier |= leaf.kind == LeafKind::Identifier;
        all_identifier &= leaf.kind == LeafKind::Identifier;
        any_literal |= leaf.kind == LeafKind::Literal;
        any_multiline |= leaf.is_multiline_literal;
        match first {
            None => first = Some((leaf.kind, digest)),
            Some((_, prev)) if prev != digest => all_equal = false,
            Some(_) => {}
        }
        if distinct_count <= RARITY_SAMPLE_CAP && distinct.insert(digest) {
            distinct_count = distinct_count.saturating_add(1);
        }
    }
    ColumnStats {
        all_equal,
        first_kind: first.map(|(kind, _)| kind),
        any_authored,
        any_identifier,
        all_identifier,
        any_literal,
        any_multiline,
        distinct_count,
    }
}

/// Computes constant/varying position statistics for one frontier length `len`.
fn summarize_length(len: usize, indices: &[usize], members: &[MemberSummary<'_>]) -> LengthStats {
    let mut const_authored = 0_usize;
    let mut const_identifiers = 0_usize;
    let mut max_authored = 0_usize;
    let mut varying_scored: Vec<(usize, usize)> = Vec::new();
    let mut varying_ids_scored: Vec<(usize, usize)> = Vec::new();
    let mut varying_lits: Vec<usize> = Vec::new();
    let mut has_any_multiline_varying = false;
    let mut has_mixed_pop_at_id = false;

    for pos in 0..len {
        let col = summarize_column(pos, indices, members);
        if col.any_authored {
            max_authored = max_authored.saturating_add(1);
        }
        if col.all_equal {
            if let Some(kind) = col.first_kind {
                if kind.is_authored() {
                    const_authored = const_authored.saturating_add(1);
                }
                if kind == LeafKind::Identifier {
                    const_identifiers = const_identifiers.saturating_add(1);
                }
            }
        } else if col.any_authored {
            has_any_multiline_varying |= col.any_multiline;
            varying_scored.push((col.distinct_count, pos));
            if col.any_identifier {
                has_mixed_pop_at_id |= !col.all_identifier;
                varying_ids_scored.push((col.distinct_count, pos));
            }
            if col.any_literal {
                varying_lits.push(pos);
            }
        }
    }

    let by_rarity = |left: &(usize, usize), right: &(usize, usize)| {
        right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1))
    };
    sort_small_or_std(&mut varying_scored, by_rarity);
    sort_small_or_std(&mut varying_ids_scored, by_rarity);
    LengthStats {
        const_authored,
        const_identifiers,
        max_authored,
        varying_by_rarity: varying_scored.into_iter().map(|(_, pos)| pos).collect(),
        varying_ids_by_rarity: varying_ids_scored.into_iter().map(|(_, pos)| pos).collect(),
        varying_lits,
        has_any_multiline_varying,
        has_mixed_pop_at_id,
    }
}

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

/// Extracts all sound witness keys for `member` against `group` at `floor`.
#[must_use]
pub fn extract_member_keys(
    member: &MemberSummary<'_>,
    group: &GroupSummary,
    floor: f64,
) -> MemberKeys {
    let Some(leaves) = &member.leaves else {
        return MemberKeys {
            is_unresolved: true,
            ..MemberKeys::default()
        };
    };
    let mut out = MemberKeys::default();
    let len = leaves.len();
    out.symmetric
        .push(RecoveryKey::ExactFrontier(hash_frontier(leaves)));

    if group.has_multiple_lengths {
        emit_cross_length_keys(leaves, floor, &mut out.symmetric);
    }
    let Some(stats) = group.stats_for(len) else {
        dedup_member_keys(&mut out);
        return out;
    };

    emit_agreement_keys(member, leaves, stats, floor, &mut out);
    emit_rename_keys(member, leaves, stats, floor, &mut out);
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
    for &digest in authored.iter().take(keep) {
        out.push(RecoveryKey::CrossLengthAuthored(digest));
    }
}

/// Emits sound positional-agreement keys (`d + 1` rarest non-multiline varying
/// positions, or majority bucket partitioned by carried text).
fn emit_agreement_keys(
    member: &MemberSummary<'_>,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    floor: f64,
    out: &mut MemberKeys,
) {
    let need_positions = max_disagreements(stats.max_authored, floor).saturating_add(1);
    let non_doc_varying: Vec<usize> = stats
        .varying_by_rarity
        .iter()
        .copied()
        .filter(|&pos| leaves.get(pos).is_some_and(|leaf| !leaf.is_multiline_literal))
        .collect();

    if !stats.has_any_multiline_varying {
        if non_doc_varying.len() < need_positions {
            emit_majority_keys(member, leaves.len(), floor, out);
        } else {
            for &pos in non_doc_varying.iter().take(need_positions) {
                emit_position_match_keys(pos, leaves, floor, &mut out.symmetric);
            }
        }
        return;
    }

    // Group has at least one multiline literal at a varying slot: every member
    // populates `full` over all varying slots so any partner with `>= d + 1`
    // non-multiline varying slots hits via `prefix -> full`.
    for &pos in &stats.varying_by_rarity {
        emit_position_match_keys(pos, leaves, floor, &mut out.full);
    }
    if non_doc_varying.len() < need_positions {
        emit_majority_keys(member, leaves.len(), floor, out);
    } else {
        for &pos in non_doc_varying.iter().take(need_positions) {
            emit_position_match_keys(pos, leaves, floor, &mut out.prefix);
        }
    }
}

/// Emits sound rename-consistency and consistent-rename keys.
fn emit_rename_keys(
    member: &MemberSummary<'_>,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    floor: f64,
    out: &mut MemberKeys,
) {
    let min_anchors = min_anchor_count_for_floor(floor)
        .and_then(|count| usize::try_from(count).ok());

    if let Some(min_anchors) = min_anchors {
        if stats.const_authored >= min_anchors {
            emit_majority_keys(member, leaves.len(), floor, out);
            return;
        }
        if stats.max_authored >= min_anchors {
            let take_count = stats
                .max_authored
                .saturating_sub(min_anchors)
                .saturating_add(1);
            for &pos in stats.varying_by_rarity.iter().take(take_count) {
                emit_position_anchor_keys(pos, leaves, stats, &mut out.symmetric);
            }
        }
    }

    emit_consistent_rename_keys(member, leaves, stats, min_anchors, floor, out);
}

/// Emits sound `consistent_rename` keys (half-identity pigeonhole when
/// `v_id > const_identifiers` with uniform identifier populations; otherwise
/// corroboration keys over `varying_ids_by_rarity`).
fn emit_consistent_rename_keys(
    member: &MemberSummary<'_>,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    min_anchors: Option<usize>,
    floor: f64,
    out: &mut MemberKeys,
) {
    let v_id = stats.varying_ids_by_rarity.len();
    if v_id == 0 {
        return;
    }
    if !stats.has_mixed_pop_at_id && v_id > stats.const_identifiers {
        let min_matched = v_id
            .saturating_sub(stats.const_identifiers)
            .saturating_add(1)
            / 2;
        let take_count = v_id.saturating_sub(min_matched).saturating_add(1);
        for &pos in stats.varying_ids_by_rarity.iter().take(take_count) {
            if let Some(leaf) = leaves.get(pos) {
                out.symmetric.push(RecoveryKey::PosKey {
                    pos: u32::try_from(pos).unwrap_or(u32::MAX),
                    digest: leaf.content_digest(),
                });
            }
        }
        return;
    }
    let small_cap = min_anchors.map_or(MAX_PAIRWISE_FALLBACK_IDS, |n| n.saturating_sub(1));
    if v_id <= small_cap {
        emit_small_rename_corroboration_keys(leaves, stats, &mut out.symmetric);
    } else {
        emit_majority_keys(member, leaves.len(), floor, out);
    }
}

/// Emits majority-bucket keys partitioned by `carries_endpoint` so carried
/// endpoints differing in text never collide with each other.
fn emit_majority_keys(
    member: &MemberSummary<'_>,
    len: usize,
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
    let keep = prefix_len_for_jaccard(member.carried_shingles.len(), floor);
    for &shingle in member.carried_shingles.iter().take(keep) {
        out.symmetric.push(RecoveryKey::CarriedShingle(shingle));
    }
}

/// Emits `PosKey` plus sorted `PosLiteralShingle` prefix for one position.
fn emit_position_match_keys(
    pos: usize,
    leaves: &[LeafSummary<'_>],
    floor: f64,
    out: &mut Vec<RecoveryKey>,
) {
    let Some(leaf) = leaves.get(pos) else {
        return;
    };
    let pos_u32 = u32::try_from(pos).unwrap_or(u32::MAX);
    out.push(RecoveryKey::PosKey {
        pos: pos_u32,
        digest: leaf.content_digest(),
    });
    if leaf.kind == LeafKind::Literal && !leaf.shingles.is_empty() {
        let keep = prefix_len_for_jaccard(leaf.shingles.len(), floor);
        for &shingle in leaf.shingles.iter().take(keep) {
            out.push(RecoveryKey::PosLiteralShingle {
                pos: pos_u32,
                shingle,
            });
        }
    }
}

/// Emits all non-constant anchor witnesses touching `pos`: `PosKey`,
/// `RepeatId` pairs touching `pos`, and `EchoPair` pairs touching `pos`.
fn emit_position_anchor_keys(
    pos: usize,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    out: &mut Vec<RecoveryKey>,
) {
    let Some(leaf) = leaves.get(pos) else {
        return;
    };
    let pos_u32 = u32::try_from(pos).unwrap_or(u32::MAX);
    out.push(RecoveryKey::PosKey {
        pos: pos_u32,
        digest: leaf.content_digest(),
    });
    if leaf.kind == LeafKind::Identifier {
        emit_id_repeat_and_echo_keys(pos, pos_u32, leaf, leaves, stats, out);
    } else if leaf.kind == LeafKind::Literal {
        emit_literal_echo_keys(pos_u32, leaf, leaves, stats, out);
    }
}

/// Emits `RepeatId` and `EchoPair` keys for an identifier at `pos`.
fn emit_id_repeat_and_echo_keys(
    pos: usize,
    pos_u32: u32,
    leaf: &LeafSummary<'_>,
    leaves: &[LeafSummary<'_>],
    stats: &LengthStats,
    out: &mut Vec<RecoveryKey>,
) {
    for &other in &stats.varying_ids_by_rarity {
        if other != pos
            && leaves
                .get(other)
                .is_some_and(|other_leaf| other_leaf.kind == LeafKind::Identifier && other_leaf.key == leaf.key)
        {
            out.push(RecoveryKey::RepeatId {
                first: u32::try_from(pos.min(other)).unwrap_or(u32::MAX),
                second: u32::try_from(pos.max(other)).unwrap_or(u32::MAX),
            });
        }
    }
    for &lit_pos in &stats.varying_lits {
        if leaves
            .get(lit_pos)
            .is_some_and(|lit| contains_at_symbol_boundary(lit.bytes, leaf.bytes))
        {
            out.push(RecoveryKey::EchoPair {
                id_pos: pos_u32,
                lit_pos: u32::try_from(lit_pos).unwrap_or(u32::MAX),
            });
        }
    }
}

/// Emits `EchoPair` keys for a literal at `pos_u32`.
fn emit_literal_echo_keys(
    pos_u32: u32,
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
                id_pos: u32::try_from(id_pos).unwrap_or(u32::MAX),
                lit_pos: pos_u32,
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
        let Some(l1) = leaves.get(p1).filter(|leaf| leaf.kind == LeafKind::Identifier) else {
            continue;
        };
        let p1_u32 = u32::try_from(p1).unwrap_or(u32::MAX);
        for &lit_pos in &stats.varying_lits {
            if leaves
                .get(lit_pos)
                .is_some_and(|lit| contains_at_symbol_boundary(lit.bytes, l1.bytes))
            {
                out.push(RecoveryKey::EchoPair {
                    id_pos: p1_u32,
                    lit_pos: u32::try_from(lit_pos).unwrap_or(u32::MAX),
                });
            }
        }
        for &p2 in ids.iter().skip(idx_a.saturating_add(1)) {
            let Some(l2) = leaves.get(p2).filter(|leaf| leaf.kind == LeafKind::Identifier) else {
                continue;
            };
            emit_id_pair_corroboration(p1, l1, p2, l2, out);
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
    let first = u32::try_from(lo).unwrap_or(u32::MAX);
    let second = u32::try_from(hi).unwrap_or(u32::MAX);
    if lo_leaf.key == hi_leaf.key {
        out.push(RecoveryKey::RepeatId { first, second });
        return;
    }
    let (len_diff, tags) = sibling_boundary_witnesses(lo_leaf.bytes, hi_leaf.bytes);
    for (side, byte) in tags.into_iter().flatten() {
        out.push(RecoveryKey::SiblingBoundary {
            first,
            second,
            len_diff,
            side,
            byte,
        });
    }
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
    let mut state = mix_u64(FNV_OFFSET, u64::try_from(leaves.len()).unwrap_or(u64::MAX));
    for leaf in leaves {
        state = mix_u64(state, leaf.exact_digest());
    }
    state
}

/// Mixes one `u64` word into FNV-1a state.
const fn mix_u64(state: u64, word: u64) -> u64 {
    (state ^ word).wrapping_mul(FNV_PRIME)
}

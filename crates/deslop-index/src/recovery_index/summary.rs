//! Group-wide frontier column summaries for [`crate::recovery_index`]
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).

use super::id_classes::IdClasses;
use crate::fnv::{sort_small_or_std, SmallMap, SmallSet};

/// FNV-1a 64-bit offset basis for deterministic leaf/frontier hashing.
pub(super) const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime multiplier.
const FNV_PRIME: u64 = 0x0100_0000_01b3;
/// Cap on distinct-value counting when ranking varying positions by rarity.
const RARITY_SAMPLE_CAP: usize = 32;

/// Mixes one `u64` word into FNV-1a state.
pub(super) const fn mix_u64(state: u64, word: u64) -> u64 {
    (state ^ word).wrapping_mul(FNV_PRIME)
}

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
#[derive(Debug)]
pub struct GroupSummary {
    /// Whether the group holds more than one distinct resolved frontier length.
    pub has_multiple_lengths: bool,
    /// Per-length classification of constant vs varying positions.
    per_length: Vec<(usize, LengthStats)>,
    /// Group-wide frequency of each carried-endpoint shingle (rarest-first prefix order).
    pub(super) carried_shingle_freq: SmallMap<u64, usize>,
}

/// Constant/varying position statistics for all members sharing frontier length `P`.
#[derive(Debug)]
pub(super) struct LengthStats {
    /// Number of constant authored positions across all members of this length.
    pub(super) const_authored: usize,
    /// Number of constant identifier positions across all members of this length.
    pub(super) const_identifiers: usize,
    /// Number of constant literal positions across all members of this length.
    pub(super) const_literals: usize,
    /// Number of positions where every member of this length carries a literal.
    pub(super) guaranteed_aligned_literals: usize,
    /// Number of positions that are authored in at least one member.
    pub(super) max_authored: usize,
    /// Varying authored positions ordered from rarest (most distinct values) first.
    pub(super) varying_by_rarity: Vec<usize>,
    /// Varying identifier positions ordered from rarest first.
    pub(super) varying_ids_by_rarity: Vec<usize>,
    /// True for each slot in `varying_ids_by_rarity` with `<= RARITY_SAMPLE_CAP` distinct values.
    pub(super) varying_id_low_card: Vec<bool>,
    /// Exact column-equality class id (`1:1` with `varying_ids_by_rarity`): two
    /// slots share a class iff every member has equal identifier keys at both.
    pub(super) varying_id_class: Vec<usize>,
    /// Identifier-vector classes over `varying_ids_by_rarity`
    /// ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-CLASS-SPLIT]).
    pub(super) id_classes: IdClasses,
    /// Varying literal positions (any member carries a literal there).
    pub(super) varying_lits: Vec<usize>,
    /// True when any member has a multi-line literal at a varying slot.
    pub(super) has_any_multiline_varying: bool,
    /// True when any varying identifier slot is non-identifier in some member.
    pub(super) has_mixed_pop_at_id: bool,
    /// Per-varying-literal-position shingle frequency map (rarest-first prefix order).
    lit_shingle_freq: Vec<(usize, SmallMap<u64, usize>)>,
    /// Constant columns `(pos, kind, content_digest)` verified on incremental members.
    const_columns: Vec<(usize, LeafKind, u64)>,
    /// Non-authored columns verified on incremental members so `max_authored` holds.
    non_authored_columns: Vec<usize>,
    /// Positions where every settled member carried a literal leaf.
    guaranteed_literal_columns: Vec<usize>,
    /// Adjacent column pairs sharing a `varying_id_class` equivalence class.
    id_equiv_pairs: Vec<(usize, usize)>,
}

impl LengthStats {
    /// True when every pair of this length has at least one aligned literal
    /// position and no literal column is constant, so any corroborated rename
    /// under `rename_consistency` must affirm a varying literal (`PosKey`/`EchoPair`).
    pub(super) const fn needs_varying_literal_for_rename(&self) -> bool {
        self.const_literals == 0 && self.guaranteed_aligned_literals > 0
    }

    /// Returns the shingle frequency map for varying literal position `pos`, if populated.
    pub(super) fn shingle_freq_for(&self, pos: usize) -> Option<&SmallMap<u64, usize>> {
        slotted(&self.lit_shingle_freq, pos)
    }
}

impl GroupSummary {
    /// Summarizes all resolved members of one same-hash recovery group in one
    /// linear scan over their frontiers.
    #[must_use]
    pub fn build(members: &[MemberSummary<'_>]) -> Self {
        let (distinct_lens, by_len) = partition_by_length(members);
        let has_multiple_lengths = distinct_lens.len() > 1;
        let per_length = distinct_lens
            .into_iter()
            .filter_map(|len| {
                by_len
                    .get(&len)
                    .map(|indices| (len, summarize_length(len, indices, members)))
            })
            .collect();
        let carried_shingle_freq = count_carried_shingles(members);
        Self {
            has_multiple_lengths,
            per_length,
            carried_shingle_freq,
        }
    }

    /// Looks up length statistics for frontier length `len`.
    pub(super) fn stats_for(&self, len: usize) -> Option<&LengthStats> {
        slotted(&self.per_length, len)
    }

    /// True when `member` preserves every group-wide invariant this summary
    /// relied on when indexing settled members, so incremental key extraction
    /// against `self` is sound without rebuilding the group summary
    /// ([PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY]).
    #[must_use]
    pub fn compatible_with(&self, member: &MemberSummary<'_>) -> bool {
        let Some(leaves) = &member.leaves else {
            return true;
        };
        let Some(stats) = self.stats_for(leaves.len()) else {
            return false;
        };
        stats.compatible_with(leaves)
    }
}

impl LengthStats {
    /// Checks every column and class invariant against an arriving frontier.
    fn compatible_with(&self, leaves: &[LeafSummary<'_>]) -> bool {
        let const_ok = self.const_columns.iter().all(|&(pos, kind, digest)| {
            leaves
                .get(pos)
                .is_some_and(|leaf| leaf.kind == kind && leaf.content_digest() == digest)
        });
        let non_auth_ok = self
            .non_authored_columns
            .iter()
            .all(|&pos| leaves.get(pos).is_some_and(|leaf| !leaf.kind.is_authored()));
        let lit_ok = self.guaranteed_literal_columns.iter().all(|&pos| {
            leaves
                .get(pos)
                .is_some_and(|leaf| leaf.kind == LeafKind::Literal)
        });
        let multiline_ok = self.has_any_multiline_varying
            || self.varying_by_rarity.iter().all(|&pos| {
                leaves
                    .get(pos)
                    .is_some_and(|leaf| !leaf.is_multiline_literal)
            });
        let pop_ok = self.has_mixed_pop_at_id
            || self.varying_ids_by_rarity.iter().all(|&pos| {
                leaves
                    .get(pos)
                    .is_some_and(|leaf| leaf.kind == LeafKind::Identifier)
            });
        let equiv_ok = self.id_equiv_pairs.iter().all(|&(left, right)| {
            leaves
                .get(left)
                .zip(leaves.get(right))
                .is_some_and(|(a, b)| a.key == b.key)
        });
        const_ok
            && non_auth_ok
            && lit_ok
            && multiline_ok
            && pop_ok
            && equiv_ok
            && self
                .id_classes
                .compatible_with(leaves, &self.varying_ids_by_rarity)
    }
}

/// The value a `(position, value)` table stores under `position`.
fn slotted<T>(table: &[(usize, T)], position: usize) -> Option<&T> {
    table
        .iter()
        .find(|(stored, _)| *stored == position)
        .map(|(_, value)| value)
}

/// The resolved frontier of member `idx`, when it has one.
pub(super) fn frontier_at<'members, 'leaf>(
    members: &'members [MemberSummary<'leaf>],
    idx: usize,
) -> Option<&'members [LeafSummary<'leaf>]> {
    members.get(idx)?.leaves.as_deref()
}

/// Groups resolved member indices by frontier length, keeping first-seen order.
fn partition_by_length(members: &[MemberSummary<'_>]) -> (Vec<usize>, SmallMap<usize, Vec<usize>>) {
    let mut by_len: SmallMap<usize, Vec<usize>> = SmallMap::default();
    let mut distinct_lens = Vec::new();
    for (idx, member) in members.iter().enumerate() {
        if let Some(leaves) = &member.leaves {
            let len = leaves.len();
            if by_len.get(&len).is_none() {
                distinct_lens.push(len);
            }
            by_len.update_or_default(len, |indices| indices.push(idx));
        }
    }
    (distinct_lens, by_len)
}

/// Column bitmask flags for [`ColumnAcc`].
const COL_DIFFERS: u8 = 1 << 0;
/// Bit set once any authored leaf is observed in the column.
const COL_ANY_AUTHORED: u8 = 1 << 1;
/// Bit set once any identifier leaf is observed in the column.
const COL_ANY_IDENTIFIER: u8 = 1 << 2;
/// Bit set once any non-identifier leaf is observed in the column.
const COL_ANY_NON_IDENTIFIER: u8 = 1 << 3;
/// Bit set once any literal leaf is observed in the column.
const COL_ANY_LITERAL: u8 = 1 << 4;
/// Bit set once any multi-line literal leaf is observed in the column.
const COL_ANY_MULTILINE: u8 = 1 << 5;
/// Bit set once any non-literal leaf is observed in the column.
const COL_ANY_NON_LITERAL: u8 = 1 << 6;

/// Mutable accumulator while scanning one frontier column across members.
struct ColumnAcc {
    /// First observed `(kind, digest)` in the column.
    first: Option<(LeafKind, u64)>,
    /// Bitmask of `COL_*` column properties.
    flags: u8,
    /// Distinct digests seen (capped at `RARITY_SAMPLE_CAP`).
    distinct: SmallSet<u64>,
    /// Count of distinct digests seen (capped at `RARITY_SAMPLE_CAP + 1`).
    distinct_count: usize,
}

impl ColumnAcc {
    /// Creates an empty column accumulator.
    fn new() -> Self {
        Self {
            first: None,
            flags: 0,
            distinct: SmallSet::default(),
            distinct_count: 0,
        }
    }

    /// True if bit `flag` is set on this column.
    const fn has(&self, flag: u8) -> bool {
        (self.flags & flag) != 0
    }

    /// Folds one leaf observation into the column summary.
    fn observe(&mut self, leaf: &LeafSummary<'_>) {
        let digest = leaf.content_digest();
        if leaf.kind.is_authored() {
            self.flags |= COL_ANY_AUTHORED;
        }
        if leaf.kind == LeafKind::Identifier {
            self.flags |= COL_ANY_IDENTIFIER;
        } else {
            self.flags |= COL_ANY_NON_IDENTIFIER;
        }
        if leaf.kind == LeafKind::Literal {
            self.flags |= COL_ANY_LITERAL;
        } else {
            self.flags |= COL_ANY_NON_LITERAL;
        }
        if leaf.is_multiline_literal {
            self.flags |= COL_ANY_MULTILINE;
        }
        match self.first {
            None => self.first = Some((leaf.kind, digest)),
            Some((_, prev)) if prev != digest => self.flags |= COL_DIFFERS,
            Some(_) => {}
        }
        if self.distinct_count <= RARITY_SAMPLE_CAP && self.distinct.insert(digest) {
            self.distinct_count = self.distinct_count.saturating_add(1);
        }
    }
}

/// Summarizes one column `pos` across `indices`.
fn summarize_column(pos: usize, indices: &[usize], members: &[MemberSummary<'_>]) -> ColumnAcc {
    let mut acc = ColumnAcc::new();
    for &member_idx in indices {
        if let Some(leaf) = frontier_at(members, member_idx).and_then(|leaves| leaves.get(pos)) {
            acc.observe(leaf);
        }
    }
    acc
}

/// Mutable builder for [`LengthStats`] across all columns of length `len`.
#[derive(Default)]
struct LengthAcc {
    /// Constant authored positions count.
    const_authored: usize,
    /// Constant identifier positions count.
    const_identifiers: usize,
    /// Constant literal positions count.
    const_literals: usize,
    /// Positions where every member carries a literal leaf.
    guaranteed_aligned_literals: usize,
    /// Authored positions count.
    max_authored: usize,
    /// Varying authored `(distinct_count, pos)`.
    varying_scored: Vec<(usize, usize)>,
    /// Varying identifier `(distinct_count, pos)`.
    varying_ids_scored: Vec<(usize, usize)>,
    /// Varying literal positions.
    varying_lits: Vec<usize>,
    /// Any multiline varying literal present.
    has_any_multiline_varying: bool,
    /// Any varying identifier column has non-identifier members.
    has_mixed_pop_at_id: bool,
    /// Constant columns recorded for incremental compatibility checks.
    const_columns: Vec<(usize, LeafKind, u64)>,
    /// Non-authored columns recorded for incremental compatibility checks.
    non_authored_columns: Vec<usize>,
    /// Guaranteed-aligned-literal columns recorded for compatibility checks.
    guaranteed_literal_columns: Vec<usize>,
}

impl LengthAcc {
    /// Folds one summarized column into the length stats.
    fn record(&mut self, pos: usize, col: &ColumnAcc) {
        if col.has(COL_ANY_AUTHORED) {
            self.max_authored = self.max_authored.saturating_add(1);
        } else {
            self.non_authored_columns.push(pos);
        }
        if col.has(COL_ANY_LITERAL) && !col.has(COL_ANY_NON_LITERAL) {
            self.guaranteed_aligned_literals = self.guaranteed_aligned_literals.saturating_add(1);
            self.guaranteed_literal_columns.push(pos);
        }
        if !col.has(COL_DIFFERS) {
            if let Some((kind, digest)) = col.first {
                self.const_columns.push((pos, kind, digest));
                self.const_authored = self
                    .const_authored
                    .saturating_add(usize::from(kind.is_authored()));
                self.const_identifiers = self
                    .const_identifiers
                    .saturating_add(usize::from(kind == LeafKind::Identifier));
                self.const_literals = self
                    .const_literals
                    .saturating_add(usize::from(kind == LeafKind::Literal));
            }
        } else if col.has(COL_ANY_AUTHORED) {
            self.record_varying(pos, col);
        }
    }

    /// Folds a varying authored column into the length stats.
    fn record_varying(&mut self, pos: usize, col: &ColumnAcc) {
        self.has_any_multiline_varying |= col.has(COL_ANY_MULTILINE);
        self.varying_scored.push((col.distinct_count, pos));
        if col.has(COL_ANY_IDENTIFIER) {
            self.has_mixed_pop_at_id |= col.has(COL_ANY_NON_IDENTIFIER);
            self.varying_ids_scored.push((col.distinct_count, pos));
        }
        if col.has(COL_ANY_LITERAL) {
            self.varying_lits.push(pos);
        }
    }

    /// Sorts varying columns rarest-first and builds [`LengthStats`].
    fn finish(mut self, indices: &[usize], members: &[MemberSummary<'_>]) -> LengthStats {
        let by_rarity = |left: &(usize, usize), right: &(usize, usize)| {
            right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1))
        };
        sort_small_or_std(&mut self.varying_scored, by_rarity);
        sort_small_or_std(&mut self.varying_ids_scored, by_rarity);
        let varying_id_low_card: Vec<bool> = self
            .varying_ids_scored
            .iter()
            .map(|&(distinct, _)| distinct <= RARITY_SAMPLE_CAP)
            .collect();
        let varying_ids_by_rarity: Vec<usize> = self
            .varying_ids_scored
            .into_iter()
            .map(|(_, pos)| pos)
            .collect();
        let varying_id_class = compute_id_equiv_classes(
            &varying_ids_by_rarity,
            indices,
            members,
            self.has_mixed_pop_at_id,
        );
        let id_equiv_pairs = id_equiv_pairs(&varying_ids_by_rarity, &varying_id_class);
        let lit_shingle_freq = count_position_shingles(&self.varying_lits, indices, members);
        let id_classes = IdClasses::build(&varying_ids_by_rarity, indices, members);
        LengthStats {
            id_classes,
            const_authored: self.const_authored,
            const_identifiers: self.const_identifiers,
            const_literals: self.const_literals,
            guaranteed_aligned_literals: self.guaranteed_aligned_literals,
            max_authored: self.max_authored,
            varying_by_rarity: self
                .varying_scored
                .into_iter()
                .map(|(_, pos)| pos)
                .collect(),
            varying_ids_by_rarity,
            varying_id_low_card,
            varying_id_class,
            varying_lits: self.varying_lits,
            has_any_multiline_varying: self.has_any_multiline_varying,
            has_mixed_pop_at_id: self.has_mixed_pop_at_id,
            lit_shingle_freq,
            const_columns: self.const_columns,
            non_authored_columns: self.non_authored_columns,
            guaranteed_literal_columns: self.guaranteed_literal_columns,
            id_equiv_pairs,
        }
    }
}

/// Representative-to-member pairs encoding every multi-column equivalence class.
fn id_equiv_pairs(id_cols: &[usize], classes: &[usize]) -> Vec<(usize, usize)> {
    let mut first_of: SmallMap<usize, usize> = SmallMap::default();
    let mut pairs = Vec::new();
    for (&col, &class_id) in id_cols.iter().zip(classes) {
        if let Some(&rep) = first_of.get(&class_id) {
            pairs.push((rep, col));
        } else {
            first_of.insert(class_id, col);
        }
    }
    pairs
}

/// Counts carried-endpoint shingle frequencies across all carried members.
fn count_carried_shingles(members: &[MemberSummary<'_>]) -> SmallMap<u64, usize> {
    let mut freq = SmallMap::default();
    for member in members {
        if member.carries_endpoint {
            count_shingles(member.carried_shingles, &mut freq);
        }
    }
    freq
}

/// Adds one count per `shingle` to `freq`.
fn count_shingles(shingles: &[u64], freq: &mut SmallMap<u64, usize>) {
    for &shingle in shingles {
        freq.update_or_default(shingle, |count| *count = count.saturating_add(1));
    }
}

/// Counts per-varying-literal-position shingle frequencies across `indices`.
fn count_position_shingles(
    varying_lits: &[usize],
    indices: &[usize],
    members: &[MemberSummary<'_>],
) -> Vec<(usize, SmallMap<u64, usize>)> {
    let mut out = Vec::new();
    for &pos in varying_lits {
        let mut freq = SmallMap::default();
        for &idx in indices {
            if let Some(leaf) = frontier_at(members, idx).and_then(|leaves| leaves.get(pos)) {
                count_shingles(leaf.shingles, &mut freq);
            }
        }
        if !freq.is_empty() {
            out.push((pos, freq));
        }
    }
    out
}

/// Selects the `prefix_len_for_jaccard` rarest shingles under the group-wide
/// `(frequency, shingle)` total order (`proofs/RecoveryIndex.lean` `prefix_filter_ordered`).
pub(super) fn rarest_shingle_prefix(
    shingles: &[u64],
    freq: Option<&SmallMap<u64, usize>>,
    floor: f64,
) -> Vec<u64> {
    let keep = crate::gate_math::prefix_len_for_jaccard(shingles.len(), floor);
    if keep == 0 || shingles.is_empty() {
        return Vec::new();
    }
    let Some(freq) = freq.filter(|map| !map.is_empty()) else {
        return shingles.iter().take(keep).copied().collect();
    };
    let mut ranked: Vec<(usize, u64)> = shingles
        .iter()
        .map(|&shingle| (freq.get(&shingle).copied().unwrap_or(0), shingle))
        .collect();
    sort_small_or_std(&mut ranked, Ord::cmp);
    ranked
        .into_iter()
        .take(keep)
        .map(|(_, shingle)| shingle)
        .collect()
}

/// Computes exact column-equality class ids for varying identifier columns
/// (`<= MAX_EQUIV_CLASS_COLS`): two columns share a class iff every member has
/// the exact same identifier key at both positions.
fn compute_id_equiv_classes(
    id_cols: &[usize],
    indices: &[usize],
    members: &[MemberSummary<'_>],
    has_mixed_pop: bool,
) -> Vec<usize> {
    const MAX_EQUIV_CLASS_COLS: usize = 16;
    if has_mixed_pop || id_cols.len() > MAX_EQUIV_CLASS_COLS {
        return (0..id_cols.len()).collect();
    }
    let mut reps: Vec<usize> = Vec::new();
    let mut classes = Vec::with_capacity(id_cols.len());
    for &col in id_cols {
        let found = reps
            .iter()
            .position(|&rep| columns_always_equal(rep, col, indices, members));
        if let Some(class_id) = found {
            classes.push(class_id);
        } else {
            classes.push(reps.len());
            reps.push(col);
        }
    }
    classes
}

/// True iff every member in `indices` has identical `key` at `col_a` and `col_b`.
fn columns_always_equal(
    col_a: usize,
    col_b: usize,
    indices: &[usize],
    members: &[MemberSummary<'_>],
) -> bool {
    indices.iter().all(|&idx| {
        frontier_at(members, idx)
            .and_then(|leaves| leaves.get(col_a).zip(leaves.get(col_b)))
            .is_some_and(|(left, right)| left.key == right.key)
    })
}

/// Computes constant/varying position statistics for one frontier length `len`.
fn summarize_length(len: usize, indices: &[usize], members: &[MemberSummary<'_>]) -> LengthStats {
    let mut acc = LengthAcc::default();
    for pos in 0..len {
        acc.record(pos, &summarize_column(pos, indices, members));
    }
    acc.finish(indices, members)
}

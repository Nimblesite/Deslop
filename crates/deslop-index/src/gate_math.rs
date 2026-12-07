//! Formally verified pair-content gate mathematics shared by `deslop-core`
//! and [`crate::recovery_index`] ([FUSED-CONTENT-GATE],
//! [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
//!
//! Every ratio, floor bound, literal comparison, shingle overlap, symbol
//! boundary check, sorted-pair lookup, and transformation-sibling affix strip
//! lives here once and is called directly from `deslop-core`.

use std::cmp::Ordering;

#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod tests;

/// Half-saturation anchor mass for rename evidence (`anchors / (anchors + 4.0)`).
pub const RENAME_EVIDENCE_HALF_MASS: f64 = 4.0;
/// Exact agreement returned when zero positions are measured.
pub const VACUOUS_AGREEMENT: f64 = 1.0;
/// Bytes per shingle when two literals' texts are compared: one `u64`.
pub const SHINGLE_BYTES: usize = size_of::<u64>();
/// The byte that makes a literal an embedded document: it spans lines.
pub const NEWLINE: u8 = b'\n';
/// IEEE-754 double bit pattern for `2^52` (`4503599627370496.0`), whose ULP is
/// `1.0`, enabling exact cast-free `const fn` conversion of every `u32`.
const F64_TWO_POW_52_BITS: u64 = 0x4330_0000_0000_0000;

/// How two differing literal texts at one position compare
/// ([FUSED-CONTENT-GATE-LITERAL-BOUND]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiteralText {
    /// Near-copies of each other (`left == right` or shingle Jaccard >= floor).
    NearCopies,
    /// Two different multi-line texts: embedded documents.
    Documents,
    /// Any other difference.
    Different,
}

/// Lossless `const fn` widening from `u32` to `u64` without `as` casts.
const fn widen_u32(value: u32) -> u64 {
    let [b0, b1, b2, b3] = value.to_le_bytes();
    u64::from_le_bytes([b0, b1, b2, b3, 0, 0, 0, 0])
}

/// Lossless `const fn` widening from `u32` to `usize` without `as` casts.
const fn widen_u32_to_usize(value: u32) -> usize {
    let mut remaining = value;
    let mut out = 0_usize;
    let mut bit = 1_usize;
    while remaining > 0 {
        if remaining & 1 != 0 {
            out |= bit;
        }
        remaining >>= 1;
        bit = bit.wrapping_shl(1);
    }
    out
}

/// Lossless `const fn` conversion of any `u32` to `f64` (bit-identical to
/// `f64::from(value)` for all `0..=u32::MAX`).
#[must_use]
pub const fn u32_to_f64(value: u32) -> f64 {
    f64::from_bits(F64_TWO_POW_52_BITS | widen_u32(value)) - f64::from_bits(F64_TWO_POW_52_BITS)
}

/// Lossless small-count conversion for agreement, Jaccard, and anchor ratios.
#[must_use]
pub fn count_f64(count: usize) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

/// Positional agreement ratio `matched / measured`, returning `1.0` when
/// `measured == 0` ([FUSED-CONTENT-GATE]).
#[must_use]
pub fn agreement_ratio(matched: usize, measured: usize) -> f64 {
    if measured == 0 {
        return VACUOUS_AGREEMENT;
    }
    count_f64(matched) / count_f64(measured)
}

/// Largest number of measured disagreements across `positions` authored slots
/// that can still clear `floor` under [`agreement_ratio`]
/// ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
#[must_use]
pub fn max_disagreements(positions: usize, floor: f64) -> usize {
    if positions == 0 || agreement_ratio(positions, positions) < floor {
        return 0;
    }
    let (mut low, mut high) = (0_usize, positions);
    while low < high {
        let mid = low.saturating_add(high.saturating_sub(low).div_ceil(2));
        if agreement_ratio(positions.saturating_sub(mid), positions) >= floor {
            low = mid;
        } else {
            high = mid.saturating_sub(1);
        }
    }
    low
}

/// Smooth evidence-mass weight `anchors / (anchors + RENAME_EVIDENCE_HALF_MASS)`
/// evaluated as a `const fn` over `u32` anchor counts.
#[must_use]
pub const fn anchor_weight_u32(anchors: u32) -> f64 {
    let mass = u32_to_f64(anchors);
    mass / (mass + RENAME_EVIDENCE_HALF_MASS)
}

/// Smooth evidence-mass weight `anchors / (anchors + RENAME_EVIDENCE_HALF_MASS)`.
#[must_use]
pub fn anchor_weight(anchors: usize) -> f64 {
    anchor_weight_u32(u32::try_from(anchors).unwrap_or(u32::MAX))
}

/// Mass discount applied to one pair's rename proof: certified at `1.0` when
/// `consistency >= 1.0` and `anchor_weight(anchors) >= support_floor`.
#[must_use]
pub fn evidence_weight(consistency: f64, anchors: usize, support_floor: f64) -> f64 {
    let weight = anchor_weight(anchors);
    if consistency >= 1.0 && weight >= support_floor {
        return 1.0;
    }
    weight
}

/// Smallest integer anchor count `a <= u32::MAX` for which
/// `anchor_weight_u32(a) >= floor` (`Some(10)` at `floor = 0.70`, since
/// `9/13 < 0.70 <= 10/14`). Returns `None` when `floor` is `NaN`, `>= 1.0`, or
/// unreachable within `u32::MAX` anchors (binary search, at most 32 steps).
#[must_use]
pub const fn min_anchor_count_for_floor(floor: f64) -> Option<usize> {
    if floor.is_nan() {
        return None;
    }
    if floor <= 0.0 {
        return Some(0);
    }
    if floor >= 1.0 || anchor_weight_u32(u32::MAX) < floor {
        return None;
    }
    let mut low = 1_u32;
    let mut high = u32::MAX;
    while low < high {
        let mid = low.saturating_add(high.saturating_sub(low) / 2);
        if anchor_weight_u32(mid) >= floor {
            high = mid;
        } else {
            low = mid.saturating_add(1);
        }
    }
    Some(widen_u32_to_usize(low))
}

/// Reads one 8-byte little-endian shingle window at `offset`.
fn read_shingle(text: &[u8], offset: usize) -> Option<u64> {
    let [b0, b1, b2, b3, b4, b5, b6, b7, ..] = text.get(offset..)? else {
        return None;
    };
    Some(u64::from_le_bytes([*b0, *b1, *b2, *b3, *b4, *b5, *b6, *b7]))
}

/// A text's distinct 8-byte shingles, strictly sorted and deduplicated
/// ([FUSED-CONTENT-GATE-LITERAL-BOUND]).
#[must_use]
pub fn shingles(text: &[u8]) -> Vec<u64> {
    if text.len() <= SHINGLE_BYTES.saturating_add(1) {
        let (buf, len) = short_shingles_buf(text);
        return buf.get(..len).unwrap_or(&[]).to_vec();
    }
    let count = text.len().saturating_sub(SHINGLE_BYTES).saturating_add(1);
    let mut distinct = Vec::with_capacity(count);
    for offset in 0..count {
        if let Some(shingle) = read_shingle(text, offset) {
            distinct.push(shingle);
        }
    }
    crate::fnv::sort_small_or_std(&mut distinct, Ord::cmp);
    distinct.dedup();
    distinct
}

/// Fast-path stack-allocated sorted shingles for texts of length `<= 9` (0..=2 shingles).
fn short_shingles_buf(text: &[u8]) -> ([u64; 2], usize) {
    if text.len() < SHINGLE_BYTES {
        return ([0, 0], 0);
    }
    let first = read_shingle(text, 0).unwrap_or(0);
    if text.len() == SHINGLE_BYTES {
        return ([first, 0], 1);
    }
    let second = read_shingle(text, 1).unwrap_or(0);
    match first.cmp(&second) {
        Ordering::Equal => ([first, 0], 1),
        Ordering::Less => ([first, second], 2),
        Ordering::Greater => ([second, first], 2),
    }
}

/// Jaccard overlap of two strictly-sorted, deduplicated `u64` shingle sets
/// ([FUSED-CONTENT-GATE-LITERAL-BOUND]).
#[must_use]
pub fn shingle_overlap(left: &[u64], right: &[u64]) -> f64 {
    let shared = sorted_u64_intersection_count(left, right);
    let union = left
        .len()
        .saturating_add(right.len())
        .saturating_sub(shared);
    if union == 0 {
        return 0.0;
    }
    count_f64(shared) / count_f64(union)
}

/// Two-pointer intersection cardinality over strictly-sorted `u64` slices.
fn sorted_u64_intersection_count(left: &[u64], right: &[u64]) -> usize {
    let (mut left_idx, mut right_idx, mut shared) = (0_usize, 0_usize, 0_usize);
    while let (Some(&left_item), Some(&right_item)) = (left.get(left_idx), right.get(right_idx)) {
        match left_item.cmp(&right_item) {
            Ordering::Less => left_idx = left_idx.saturating_add(1),
            Ordering::Greater => right_idx = right_idx.saturating_add(1),
            Ordering::Equal => {
                shared = shared.saturating_add(1);
                left_idx = left_idx.saturating_add(1);
                right_idx = right_idx.saturating_add(1);
            }
        }
    }
    shared
}

/// Whether two sorted distinct shingle sets clear `floor`.
#[must_use]
pub fn shingles_clear_floor(left: &[u64], right: &[u64], floor: f64) -> bool {
    shingle_overlap(left, right) >= floor
}

/// Whether two literal texts are near-copies at `floor`: equal bytes, or
/// sorted 8-byte shingles clearing `floor` ([FUSED-CONTENT-GATE-LITERAL-BOUND]).
#[must_use]
pub fn near_copies(left: &[u8], right: &[u8], floor: f64) -> bool {
    if left == right {
        return true;
    }
    let short_cap = SHINGLE_BYTES.saturating_add(1);
    if left.len() <= short_cap && right.len() <= short_cap {
        let (lb, ll) = short_shingles_buf(left);
        let (rb, rl) = short_shingles_buf(right);
        return shingles_clear_floor(
            lb.get(..ll).unwrap_or(&[]),
            rb.get(..rl).unwrap_or(&[]),
            floor,
        );
    }
    long_shingles_clear_floor(left, right, floor)
}

/// Heap-shingle fallback for texts exceeding `SHINGLE_BYTES + 1` bytes.
#[cfg(not(kani))]
fn long_shingles_clear_floor(left: &[u8], right: &[u8], floor: f64) -> bool {
    shingles_clear_floor(&shingles(left), &shingles(right), floor)
}

/// Under Kani, exceeding `SHINGLE_BYTES + 1` fails verification rather than
/// symbolically expanding heap `Vec` growth and sorting.
#[cfg(kani)]
fn long_shingles_clear_floor(_left: &[u8], _right: &[u8], _floor: f64) -> bool {
    kani::assert(false, "Kani harness exceeded short-shingle cap");
    false
}

/// How two literal texts compare in positional agreement: near-copies, two
/// embedded documents (both span lines), or different.
#[must_use]
pub fn literal_text(left: &[u8], right: &[u8], floor: f64) -> LiteralText {
    if near_copies(left, right, floor) {
        LiteralText::NearCopies
    } else if left.contains(&NEWLINE) && right.contains(&NEWLINE) {
        LiteralText::Documents
    } else {
        LiteralText::Different
    }
}

/// Minimum shared elements a set of size `set_len` must overlap with any
/// Jaccard-`>= floor` partner (`shared / set_len >= floor`, since `union >= set_len`).
#[must_use]
pub fn min_jaccard_overlap(set_len: usize, floor: f64) -> usize {
    if set_len == 0 || floor <= 0.0 {
        return 0;
    }
    let (mut low, mut high) = (1_usize, set_len);
    while low < high {
        let mid = low.saturating_add(high.saturating_sub(low) / 2);
        if count_f64(mid) / count_f64(set_len) >= floor {
            high = mid;
        } else {
            low = mid.saturating_add(1);
        }
    }
    low
}

/// Prefix length `set_len - min_jaccard_overlap(set_len, floor) + 1` guaranteed
/// by pigeonhole to intersect any Jaccard-`>= floor` partner
/// (`proofs/RecoveryIndex.lean` `jaccard_implies_min_overlap` +
/// `prefix_filter_ordered_asym`).
#[must_use]
pub fn prefix_len_for_jaccard(set_len: usize, floor: f64) -> usize {
    let need = min_jaccard_overlap(set_len, floor);
    if need == 0 {
        0
    } else {
        set_len.saturating_sub(need).saturating_add(1)
    }
}

/// Binary search for undirected edge `(left, right)` in a slice sorted by
/// `(lo, hi)` ([FUSED-CANDIDATE-BUCKET-RECOVERY]).
#[must_use]
pub fn candidate_exists_sorted<T>(
    existing: &[T],
    left: usize,
    right: usize,
    endpoints: impl Fn(&T) -> (usize, usize),
) -> bool {
    let key = (left.min(right), left.max(right));
    existing.binary_search_by_key(&key, endpoints).is_ok()
}

/// Returns `(prefix_len, suffix_len)` of the longest common prefix and
/// non-overlapping longest common suffix of `left` and `right`.
#[must_use]
pub fn common_affix_lens(left: &[u8], right: &[u8]) -> (usize, usize) {
    let prefix = left
        .iter()
        .zip(right)
        .take_while(|(from, to)| from == to)
        .count();
    let suffix = left
        .iter()
        .rev()
        .zip(right.iter().rev())
        .take_while(|(from, to)| from == to)
        .count()
        .min(left.len().saturating_sub(prefix))
        .min(right.len().saturating_sub(prefix));
    (prefix, suffix)
}

/// The two byte slices with their longest common prefix and longest common
/// suffix removed: what a substitution actually replaced.
#[must_use]
pub fn strip_common_affixes<'a>(left: &'a [u8], right: &'a [u8]) -> (&'a [u8], &'a [u8]) {
    let (prefix, suffix) = common_affix_lens(left, right);
    let left_core = left
        .get(prefix..left.len().saturating_sub(suffix))
        .unwrap_or_default();
    let right_core = right
        .get(prefix..right.len().saturating_sub(suffix))
        .unwrap_or_default();
    (left_core, right_core)
}

/// Boundary witnesses for a pair of distinct identifier leaves `(first, second)`
/// in one member: returns `(len_diff, [start_first, end_first, start_second, end_second])`.
#[must_use]
pub fn sibling_boundary_witnesses(first: &[u8], second: &[u8]) -> (i64, [Option<(u8, u8)>; 4]) {
    let first_len = i64::try_from(first.len()).unwrap_or(i64::MAX);
    let second_len = i64::try_from(second.len()).unwrap_or(i64::MAX);
    let len_diff = first_len.saturating_sub(second_len);
    let tags = [
        first.first().map(|&byte| (0_u8, byte)),
        first.last().map(|&byte| (1_u8, byte)),
        second.first().map(|&byte| (2_u8, byte)),
        second.last().map(|&byte| (3_u8, byte)),
    ];
    (len_diff, tags)
}

/// True for a byte that continues an identifier-like word: ASCII alphanumerics,
/// `_`, and every non-ASCII UTF-8 byte ([REPAIR-RENAME-LITERAL-ECHO]).
#[must_use]
pub const fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
}

/// True when `[start, start + len)` is delimited on both sides by a non-word
/// byte ([REPAIR-RENAME-LITERAL-ECHO]).
#[must_use]
pub fn at_symbol_boundary(bytes: &[u8], start: usize, len: usize) -> bool {
    let before = start.checked_sub(1).and_then(|index| bytes.get(index));
    let after = bytes.get(start.saturating_add(len));
    !before.is_some_and(|byte| is_word_byte(*byte))
        && !after.is_some_and(|byte| is_word_byte(*byte))
}

/// First byte offset of `needle` in `haystack`, or `None` when absent or empty.
#[must_use]
pub fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// True when `needle` occurs at least once inside `haystack` delimited on both
/// sides by non-word bytes ([REPAIR-RENAME-LITERAL-ECHO]).
#[must_use]
pub fn contains_at_symbol_boundary(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let last_start = haystack.len().saturating_sub(needle.len());
    (0..=last_start).any(|start| {
        haystack.get(start..start.saturating_add(needle.len())) == Some(needle)
            && at_symbol_boundary(haystack, start, needle.len())
    })
}

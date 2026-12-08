//! Chunked upper-triangular pair relation matrix for [`super::group_members`].

use super::ClusterKind;

/// Compact 1-byte encoding of `Option<ClusterKind>` for dense upper-triangular storage.
const KIND_NONE: u8 = 0;
/// Bitmask for the encoded [`ClusterKind`] in the low 3 bits of a cell.
const KIND_MASK: u8 = 0x07;
/// High bit marking a pair closed by a published star at its exact clone level.
const KIND_CLOSED_BIT: u8 = 0x80;
/// Row chunk size when sharding a large cluster's triangular matrix across workers.
const PARALLEL_ROW_CHUNK: usize = 16;
/// Encoded `ClusterKind::Identical`.
const KIND_IDENTICAL: u8 = 1;
/// Encoded `ClusterKind::NearlyIdentical`.
const KIND_NEARLY_IDENTICAL: u8 = 2;
/// Encoded `ClusterKind::SameBehavior`.
const KIND_SAME_BEHAVIOR: u8 = 3;
/// Encoded `ClusterKind::LooselySimilar`.
const KIND_LOOSELY_SIMILAR: u8 = 4;
/// Encoded `ClusterKind::StructuralOnly`.
const KIND_STRUCTURAL_ONLY: u8 = 5;

/// Encodes `Option<ClusterKind>` into one byte.
pub(super) const fn encode_kind(kind: Option<ClusterKind>) -> u8 {
    match kind {
        None => KIND_NONE,
        Some(ClusterKind::Identical) => KIND_IDENTICAL,
        Some(ClusterKind::NearlyIdentical) => KIND_NEARLY_IDENTICAL,
        Some(ClusterKind::SameBehavior) => KIND_SAME_BEHAVIOR,
        Some(ClusterKind::LooselySimilar) => KIND_LOOSELY_SIMILAR,
        Some(ClusterKind::StructuralOnly) => KIND_STRUCTURAL_ONLY,
    }
}

/// Decodes one byte (ignoring [`KIND_CLOSED_BIT`]) back into `Option<ClusterKind>`.
const fn decode_kind(code: u8) -> Option<ClusterKind> {
    match code & KIND_MASK {
        KIND_IDENTICAL => Some(ClusterKind::Identical),
        KIND_NEARLY_IDENTICAL => Some(ClusterKind::NearlyIdentical),
        KIND_SAME_BEHAVIOR => Some(ClusterKind::SameBehavior),
        KIND_LOOSELY_SIMILAR => Some(ClusterKind::LooselySimilar),
        KIND_STRUCTURAL_ONLY => Some(ClusterKind::StructuralOnly),
        _ => None,
    }
}

/// Chunked upper-triangular pair relation matrix over `0..count` (`1` byte per
/// pair, `O(1)` lookup, zero `BTreeMap` node overhead, zero double-copy merge).
pub(super) struct Relations {
    /// Number of members in the cluster.
    count: usize,
    /// Rows stored per chunk (`count.max(1)` for sequential; `PARALLEL_ROW_CHUNK` for parallel).
    chunk_rows: usize,
    /// Packed `ClusterKind` codes per row chunk, for `0 <= row < col < count`.
    chunks: Vec<Vec<u8>>,
    /// Per-encoded-kind pair counts (`1..=5`) to skip absent levels in `O(1)`.
    kind_counts: [usize; 6],
}

impl Relations {
    /// Measures every pair `(row, col)` once in slice order.
    pub(super) fn measure(
        members: &[usize],
        compare: &mut impl FnMut(usize, usize) -> Option<ClusterKind>,
    ) -> Self {
        let count = members.len();
        let total = count.saturating_mul(count.saturating_sub(1)) / 2;
        let mut cells = Vec::with_capacity(total);
        let mut kind_counts = [0_usize; 6];
        for (row, &left) in members.iter().enumerate() {
            for &right in members.iter().skip(row.saturating_add(1)) {
                let code = encode_kind(compare(left.min(right), left.max(right)));
                cells.push(code);
                bump_count(&mut kind_counts, code);
            }
        }
        Self {
            count,
            chunk_rows: count.max(1),
            chunks: vec![cells],
            kind_counts,
        }
    }

    /// Measures every pair `(row, col)` across workers in chunks of rows,
    /// keeping chunk buffers directly to avoid duplicating the full matrix
    /// ([PIPELINE-DETERMINISM]).
    pub(super) fn measure_parallel<W: Send>(
        members: &[usize],
        open: &(impl Fn() -> W + Sync),
        compare: &(impl Fn(&mut W, usize, usize) -> Option<ClusterKind> + Sync),
    ) -> Result<Self, crate::CoreError> {
        let count = members.len();
        let row_indices: Vec<usize> = (0..count).collect();
        let workers = crate::shard::worker_count(count, std::num::NonZeroUsize::MIN);
        let (measured, worker_states) = crate::shard::map_chunks(
            row_indices.chunks(PARALLEL_ROW_CHUNK),
            workers,
            open,
            |state, rows: &[usize]| measure_row_chunk(rows, members, state, compare),
        )?;
        drop(worker_states);
        let (chunks, kind_counts) = collect_measured_chunks(measured);
        Ok(Self {
            count,
            chunk_rows: PARALLEL_ROW_CHUNK,
            chunks,
            kind_counts,
        })
    }

    /// Locates `(chunk_idx, offset_in_chunk)` for `row < col`.
    fn cell_coords(&self, row: usize, col: usize) -> (usize, usize) {
        let chunk_idx = row.checked_div(self.chunk_rows).unwrap_or(0);
        let first_row = chunk_idx.saturating_mul(self.chunk_rows);
        let local = row.saturating_sub(first_row);
        let span = self.count.saturating_sub(first_row);
        let before = local.saturating_mul(
            span.saturating_mul(2)
                .saturating_sub(local)
                .saturating_sub(1),
        ) / 2;
        (
            chunk_idx,
            before.saturating_add(col.saturating_sub(row).saturating_sub(1)),
        )
    }

    /// Raw stored byte (including [`KIND_CLOSED_BIT`]) for distinct positions.
    fn raw(&self, left_pos: usize, right_pos: usize) -> u8 {
        if left_pos == right_pos {
            return KIND_NONE;
        }
        let (row, col) = ordered(left_pos, right_pos);
        let (chunk_idx, offset) = self.cell_coords(row, col);
        self.chunks
            .get(chunk_idx)
            .and_then(|chunk| chunk.get(offset))
            .copied()
            .unwrap_or(KIND_NONE)
    }

    /// The measured relation between local positions `left_pos` and `right_pos`.
    pub(super) fn get(&self, left_pos: usize, right_pos: usize) -> Option<ClusterKind> {
        decode_kind(self.raw(left_pos, right_pos))
    }

    /// True if `pos` has at least one unclosed pair with exact code `target`.
    pub(super) fn has_open_pair(&self, pos: usize, target: u8) -> bool {
        (0..self.count).any(|other| other != pos && self.raw(pos, other) == target)
    }

    /// Marks every unclosed `target` pair with both endpoints in `positions` as
    /// closed, returning how many pairs were newly closed.
    pub(super) fn close_pairs(&mut self, positions: &[usize], target: u8) -> usize {
        let mut closed = 0_usize;
        for (idx, &first) in positions.iter().enumerate() {
            for &second in positions.iter().skip(idx.saturating_add(1)) {
                if self.close_one(first, second, target) {
                    closed = closed.saturating_add(1);
                }
            }
        }
        closed
    }

    /// Marks one cell closed if it currently equals `target`.
    fn close_one(&mut self, first: usize, second: usize, target: u8) -> bool {
        let (row, col) = ordered(first, second);
        let (chunk_idx, offset) = self.cell_coords(row, col);
        let Some(cell) = self
            .chunks
            .get_mut(chunk_idx)
            .and_then(|chunk| chunk.get_mut(offset))
        else {
            return false;
        };
        if *cell != target {
            return false;
        }
        *cell |= KIND_CLOSED_BIT;
        true
    }

    /// Total number of upper-triangular pairs stored.
    pub(super) fn total_pairs(&self) -> usize {
        self.count.saturating_mul(self.count.saturating_sub(1)) / 2
    }

    /// Count of measured pairs having `kind`.
    pub(super) fn count_of(&self, kind: ClusterKind) -> usize {
        self.kind_counts
            .get(usize::from(encode_kind(Some(kind))))
            .copied()
            .unwrap_or(0)
    }
}

/// Orders two positions as `(min, max)` for upper-triangular addressing.
const fn ordered(left: usize, right: usize) -> (usize, usize) {
    if left < right {
        (left, right)
    } else {
        (right, left)
    }
}

/// Increments the histogram bucket for `code`.
fn bump_count(counts: &mut [usize; 6], code: u8) {
    if let Some(slot) = counts.get_mut(usize::from(code)) {
        *slot = slot.saturating_add(1);
    }
}

/// Collects worker chunk buffers and sums their per-kind pair counts.
fn collect_measured_chunks(measured: Vec<(Vec<u8>, [usize; 6])>) -> (Vec<Vec<u8>>, [usize; 6]) {
    let mut chunks = Vec::with_capacity(measured.len());
    let mut kind_counts = [0_usize; 6];
    for (chunk_cells, chunk_counts) in measured {
        chunks.push(chunk_cells);
        for (dst, src) in kind_counts.iter_mut().zip(chunk_counts) {
            *dst = dst.saturating_add(src);
        }
    }
    (chunks, kind_counts)
}

/// Evaluates one chunk of upper-triangular rows `(row, col)` with `col > row`.
fn measure_row_chunk<W>(
    rows: &[usize],
    members: &[usize],
    state: &mut W,
    compare: &(impl Fn(&mut W, usize, usize) -> Option<ClusterKind> + Sync),
) -> (Vec<u8>, [usize; 6]) {
    let mut cells = Vec::new();
    let mut counts = [0_usize; 6];
    for &row in rows {
        let Some(&left) = members.get(row) else {
            continue;
        };
        for &right in members.iter().skip(row.saturating_add(1)) {
            let code = encode_kind(compare(state, left.min(right), left.max(right)));
            cells.push(code);
            bump_count(&mut counts, code);
        }
    }
    (cells, counts)
}

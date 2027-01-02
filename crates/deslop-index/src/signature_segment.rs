//! One stored run of signatures: each distinct one once
//! ([LSH-SIGNATURE-INTERN]), its slots as short codes
//! ([LSH-SIGNATURE-SLOT-CODES]).
//!
//! A generated table repeats one row shape thousands of times and every
//! repeat has the same signature. A segment keeps one row per distinct
//! signature and one `u32` per record naming its row, so a repeat costs
//! four bytes.

use std::ops::Range;

use crate::{
    fnv::SmallMap,
    slot_codes::{LiveCodes, Recoding, SlotCodes},
};

#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod tests;

/// Largest code a two-byte slot holds.
#[cfg(not(kani))]
const NARROW_MAX: u32 = 0xffff;
/// Under Kani the second code already needs a wide row, so the proofs reach
/// both widths and the change between them.
#[cfg(kani)]
const NARROW_MAX: u32 = 0;

/// FNV-1a 64-bit offset basis, the seed of [`digest`].
#[cfg(not(kani))]
const DIGEST_SEED: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime, the multiplier of [`digest`].
#[cfg(not(kani))]
const DIGEST_PRIME: u64 = 0x0100_0000_01b3;

/// One stored signature, borrowed. Slots of two rows coded by the same
/// [`SlotCodes`] are equal exactly when the signatures' own slots are.
#[derive(Debug, Clone, Copy)]
pub enum SlotRow<'a, const W: usize> {
    /// Every code fits two bytes.
    Narrow(&'a [u16; W]),
    /// Four-byte slots: codes past two bytes, or uncoded values.
    Wide(&'a [u32; W]),
}

impl<'a, const W: usize> From<&'a [u32; W]> for SlotRow<'a, W> {
    fn from(row: &'a [u32; W]) -> Self {
        Self::Wide(row)
    }
}

impl<'a, const W: usize> SlotRow<'a, W> {
    /// The slot at `position`.
    #[must_use]
    pub fn slot(self, position: usize) -> Option<u32> {
        match self {
            Self::Narrow(row) => row.get(position).copied().map(u32::from),
            Self::Wide(row) => row.get(position).copied(),
        }
    }

    /// Slots at which the two rows agree.
    #[must_use]
    pub fn agreements(self, other: Self) -> u32 {
        match (self, other) {
            (Self::Narrow(left), Self::Narrow(right)) => {
                count_equal(left.iter().zip(right).map(|(l, r)| l == r))
            }
            (Self::Wide(left), Self::Wide(right)) => {
                count_equal(left.iter().zip(right).map(|(l, r)| l == r))
            }
            (Self::Narrow(narrow), Self::Wide(wide)) | (Self::Wide(wide), Self::Narrow(narrow)) => {
                count_equal(narrow.iter().zip(wide).map(|(&n, &w)| u32::from(n) == w))
            }
        }
    }

    /// Whether every slot agrees.
    fn is_same(self, other: Self) -> bool {
        usize::try_from(self.agreements(other)).is_ok_and(|agreeing| agreeing == W)
    }

    /// The slots in order.
    fn slots(self) -> impl Iterator<Item = u32> + 'a {
        (0..W).filter_map(move |position| self.slot(position))
    }
}

/// How many of `agreeing` are true.
fn count_equal(agreeing: impl Iterator<Item = bool>) -> u32 {
    agreeing.fold(0, |total: u32, same| total.saturating_add(u32::from(same)))
}

/// Distinct coded rows, two bytes a slot until one needs four.
#[derive(Debug)]
enum Rows<const W: usize> {
    /// Every code fits two bytes.
    Narrow(Vec<[u16; W]>),
    /// Some code does not.
    Wide(Vec<[u32; W]>),
}

impl<const W: usize> Default for Rows<W> {
    fn default() -> Self {
        Self::Narrow(Vec::new())
    }
}

/// `row` in two-byte slots, when every code fits.
fn narrowed<const W: usize>(row: &[u32; W]) -> Option<[u16; W]> {
    let mut narrow = [0; W];
    for (slot, &code) in narrow.iter_mut().zip(row) {
        if code > NARROW_MAX {
            return None;
        }
        *slot = u16::try_from(code).ok()?;
    }
    Some(narrow)
}

impl<const W: usize> Rows<W> {
    /// Rows held.
    fn len(&self) -> usize {
        match self {
            Self::Narrow(rows) => rows.len(),
            Self::Wide(rows) => rows.len(),
        }
    }

    /// The row at `position`.
    fn get(&self, position: usize) -> Option<SlotRow<'_, W>> {
        match self {
            Self::Narrow(rows) => rows.get(position).map(SlotRow::Narrow),
            Self::Wide(rows) => rows.get(position).map(SlotRow::Wide),
        }
    }

    /// Appends `row`, widening every row first when it needs that.
    fn push(&mut self, row: &[u32; W]) {
        if let Self::Narrow(rows) = self {
            if let Some(narrow) = narrowed(row) {
                rows.push(narrow);
                return;
            }
            self.widen();
        }
        if let Self::Wide(rows) = self {
            rows.push(*row);
        }
    }

    /// Gives every slot four bytes.
    fn widen(&mut self) {
        if let Self::Narrow(rows) = self {
            *self = Self::Wide(rows.iter().map(|row| row.map(u32::from)).collect());
        }
    }

    /// Rewrites every row through `recoding`.
    fn recode(&mut self, recoding: &Recoding) {
        if recoding.largest() > NARROW_MAX {
            self.widen();
        }
        match self {
            Self::Narrow(rows) => {
                for row in rows {
                    let moved = recoding.apply(row.iter().copied().map(u32::from));
                    *row = narrowed(&moved).unwrap_or(*row);
                }
            }
            Self::Wide(rows) => {
                for row in rows {
                    *row = recoding.apply(row.iter().copied());
                }
            }
        }
    }

    /// Keeps only the rows `keep` marks, in order.
    fn retain(&mut self, keep: &[bool]) {
        let mut flags = keep.iter().copied();
        let mut kept = || flags.next().unwrap_or(false);
        match self {
            Self::Narrow(rows) => rows.retain(|_| kept()),
            Self::Wide(rows) => rows.retain(|_| kept()),
        }
    }

    /// Makes room for exactly `extra` more rows.
    fn reserve_exact(&mut self, extra: usize) {
        match self {
            Self::Narrow(rows) => rows.reserve_exact(extra),
            Self::Wide(rows) => rows.reserve_exact(extra),
        }
    }

    /// Gives back unused capacity.
    fn shrink_to_fit(&mut self) {
        match self {
            Self::Narrow(rows) => rows.shrink_to_fit(),
            Self::Wide(rows) => rows.shrink_to_fit(),
        }
    }

    /// Rows there is room for.
    #[cfg(any(test, kani))]
    fn capacity(&self) -> usize {
        match self {
            Self::Narrow(rows) => rows.capacity(),
            Self::Wide(rows) => rows.capacity(),
        }
    }
}

/// A run of signatures, positionally 1:1 with a run of fingerprints,
/// holding each distinct signature once.
#[derive(Debug, Default)]
pub struct SignatureSegment<const W: usize> {
    /// Every distinct signature a record refers to, in first-seen order.
    rows: Rows<W>,
    /// The row of each record, in record order.
    ids: Vec<u32>,
}

impl<const W: usize> SignatureSegment<W> {
    /// A segment holding `signatures` in order, coded by `codes`.
    #[must_use]
    pub fn from_signatures(codes: &mut SlotCodes<W>, signatures: &[[u32; W]]) -> Self {
        let mut builder = SegmentBuilder::default();
        builder.extend(codes, signatures);
        builder.finish()
    }

    /// Records in the segment.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether the segment holds no record.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Distinct signatures stored.
    #[must_use]
    pub fn distinct(&self) -> usize {
        self.rows.len()
    }

    /// Bytes the distinct signatures take.
    #[must_use]
    pub fn row_bytes(&self) -> usize {
        self.rows.len().saturating_mul(match self.rows {
            Rows::Narrow(_) => size_of::<[u16; W]>(),
            Rows::Wide(_) => size_of::<[u32; W]>(),
        })
    }

    /// The signature of the record at `within`.
    #[must_use]
    pub fn get(&self, within: usize) -> Option<SlotRow<'_, W>> {
        let id = self.ids.get(within).copied()?;
        self.rows.get(usize::try_from(id).ok()?)
    }

    /// Inserts `signatures` before the record at `within`. Only signatures
    /// the segment lacks take room, and exactly that much
    /// ([LIVE-SCHEDULER-HEAP-STEADY]).
    pub fn splice(&mut self, within: usize, codes: &mut SlotCodes<W>, signatures: &[[u32; W]]) {
        let mut incoming = SegmentBuilder::default();
        incoming.extend(codes, signatures);
        let homes = self.settle_rows(&incoming);
        let ids = incoming.segment.ids.iter().map(|&id| {
            usize::try_from(id)
                .ok()
                .and_then(|row| homes.get(row).copied())
                .unwrap_or(u32::MAX)
        });
        let at = within.min(self.ids.len());
        self.ids.reserve_exact(ids.len());
        drop(self.ids.splice(at..at, ids));
    }

    /// The position here of each row of `incoming`, appending the rows this
    /// segment lacks.
    fn settle_rows(&mut self, incoming: &SegmentBuilder<W>) -> Vec<u32> {
        let mut homes = vec![None; incoming.segment.distinct()];
        for (position, row) in (0_u32..).zip(self.each_row()) {
            let home = incoming
                .find(digest(row), row)
                .and_then(|id| homes.get_mut(usize::try_from(id).ok()?));
            if let Some(home) = home {
                *home = Some(position);
            }
        }
        let lacking = homes.iter().filter(|home| home.is_none()).count();
        self.rows.reserve_exact(lacking);
        let mut next = u32::try_from(self.rows.len()).unwrap_or(u32::MAX);
        homes
            .into_iter()
            .zip(incoming.segment.each_row())
            .map(|(home, row)| {
                home.unwrap_or_else(|| {
                    self.rows.push(&widened(row));
                    let id = next;
                    next = next.saturating_add(1);
                    id
                })
            })
            .collect()
    }

    /// Every distinct row, in stored order.
    fn each_row(&self) -> impl Iterator<Item = SlotRow<'_, W>> {
        (0..self.rows.len()).filter_map(|position| self.rows.get(position))
    }

    /// Removes the records in `range`, then drops every signature no
    /// record refers to, so an edit that replaces a file's records leaves
    /// none of the old signatures behind ([LIVE-SCHEDULER-HEAP-STEADY]).
    pub fn drain(&mut self, range: Range<usize>) {
        let stop = range.end.min(self.ids.len());
        drop(self.ids.drain(range.start.min(stop)..stop));
        self.ids.shrink_to_fit();
        self.drop_unused_rows();
    }

    /// Drops every row no record refers to; the rest keep their order.
    fn drop_unused_rows(&mut self) {
        let mut used = vec![false; self.rows.len()];
        for &id in &self.ids {
            if let Some(flag) = usize::try_from(id).ok().and_then(|row| used.get_mut(row)) {
                *flag = true;
            }
        }
        if used.iter().all(|&flag| flag) {
            return;
        }
        self.rows.retain(&used);
        self.rows.shrink_to_fit();
        self.renumber(&used);
    }

    /// Renames each record's row to its position among the `used` ones.
    fn renumber(&mut self, used: &[bool]) {
        let mut next = 0_u32;
        let moved: Vec<u32> = used
            .iter()
            .map(|&flag| {
                let position = next;
                next = next.saturating_add(u32::from(flag));
                position
            })
            .collect();
        for id in &mut self.ids {
            let position = usize::try_from(*id)
                .ok()
                .and_then(|row| moved.get(row).copied());
            *id = position.unwrap_or(*id);
        }
    }

    /// Rewrites every slot through `recoding`.
    pub fn recode(&mut self, recoding: &Recoding) {
        self.rows.recode(recoding);
    }

    /// Marks every code this segment uses.
    pub fn mark(&self, live: &mut LiveCodes) {
        for row in self.each_row() {
            live.mark(row.slots());
        }
    }
}

/// A segment under construction, with an index of the rows it holds so a
/// repeat is dropped as it arrives. The index is freed when the segment is
/// finished: a finished one is read by position only.
#[derive(Debug, Default)]
pub struct SegmentBuilder<const W: usize> {
    /// The records so far.
    segment: SignatureSegment<W>,
    /// Digest → the first row that produced it.
    lookup: SmallMap<u64, u32>,
}

impl<const W: usize> SegmentBuilder<W> {
    /// Appends `signatures`, coded by `codes`.
    pub fn extend(&mut self, codes: &mut SlotCodes<W>, signatures: &[[u32; W]]) {
        self.segment.ids.reserve(signatures.len());
        codes.encode_each(signatures, |coded| {
            let id = self.intern(coded);
            self.segment.ids.push(id);
        });
    }

    /// Distinct signatures so far.
    #[must_use]
    pub fn distinct(&self) -> usize {
        self.segment.distinct()
    }

    /// The finished segment, at its exact size.
    #[must_use]
    pub fn finish(self) -> SignatureSegment<W> {
        let mut segment = self.segment;
        segment.rows.shrink_to_fit();
        segment.ids.shrink_to_fit();
        segment
    }

    /// The row equal to `row`, whose digest is `key`, when it is indexed.
    fn find(&self, key: u64, row: SlotRow<'_, W>) -> Option<u32> {
        self.lookup.get(&key).copied().filter(|&id| {
            usize::try_from(id)
                .ok()
                .and_then(|position| self.segment.rows.get(position))
                .is_some_and(|stored| stored.is_same(row))
        })
    }

    /// The row of `coded`, stored when it is new. A digest another row
    /// already claimed keeps its first owner: the newcomer is stored
    /// unshared, which costs space and nothing else.
    fn intern(&mut self, coded: &[u32; W]) -> u32 {
        let row = SlotRow::Wide(coded);
        let key = digest(row);
        if let Some(id) = self.find(key, row) {
            return id;
        }
        let id = u32::try_from(self.segment.rows.len()).unwrap_or(u32::MAX);
        self.segment.rows.push(coded);
        if self.lookup.get(&key).is_none() {
            self.lookup.insert(key, id);
        }
        id
    }
}

/// `row` in four-byte slots.
fn widened<const W: usize>(row: SlotRow<'_, W>) -> [u32; W] {
    match row {
        SlotRow::Narrow(row) => row.map(u32::from),
        SlotRow::Wide(row) => *row,
    }
}

/// FNV-1a fold of a row's slots; the same for either width.
#[cfg(not(kani))]
fn digest<const W: usize>(row: SlotRow<'_, W>) -> u64 {
    row.slots().fold(DIGEST_SEED, |state, slot| {
        (state ^ u64::from(slot)).wrapping_mul(DIGEST_PRIME)
    })
}

/// Under Kani, one bit: most rows collide, so the proofs cover the unshared
/// path no 64-bit digest would reach.
#[cfg(kani)]
fn digest<const W: usize>(row: SlotRow<'_, W>) -> u64 {
    u64::from(row.slot(0).unwrap_or(0) & 1)
}

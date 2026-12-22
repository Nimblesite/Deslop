//! Exact short codes for `MinHash` slot values ([LSH-SIGNATURE-SLOT-CODES]).
//!
//! A slot holds the smallest hash of the k-grams under a subtree, and a
//! corpus has few different k-grams, so one slot position takes only a few
//! thousand different values however many signatures there are. Each
//! position therefore numbers its values in the order they first appear,
//! and signatures store the number. Two codes at one position are equal
//! exactly when the values are, and equality is all any reader asks of a
//! slot.

/// Codes a dictionary may gain per slot position, beyond doubling, before
/// [`SlotCodes::has_outgrown`] asks for a sweep.
const SWEEP_SLACK_PER_COLUMN: usize = 16;

/// The values one slot position has taken, sorted, each with its code.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Column {
    /// Every value seen, ascending.
    values: Vec<u32>,
    /// The code of the value at the same place in `values`.
    codes: Vec<u32>,
}

impl Column {
    /// The code of `value`, numbering it next when it is new.
    fn code_of(&mut self, value: u32) -> u32 {
        match self.values.binary_search(&value) {
            Ok(at) => self.codes.get(at).copied().unwrap_or(u32::MAX),
            Err(at) => {
                let code = u32::try_from(self.values.len()).unwrap_or(u32::MAX);
                self.values.insert(at, value);
                self.codes.insert(at, code);
                code
            }
        }
    }

    /// The values in code order.
    fn in_code_order(&self) -> Vec<u32> {
        let mut ordered = vec![0; self.values.len()];
        for (&value, &code) in self.values.iter().zip(&self.codes) {
            if let Some(slot) = place(&mut ordered, code) {
                *slot = value;
            }
        }
        ordered
    }

    /// Forgets every code `live` does not mark and renumbers the rest in
    /// the same order. Returns the new number of each old code.
    fn keep(&mut self, live: &[bool]) -> Vec<u32> {
        let mut next = 0_u32;
        let moved: Vec<u32> = live
            .iter()
            .map(|&kept| {
                let code = next;
                next = next.saturating_add(u32::from(kept));
                code
            })
            .collect();
        let is_live = |code: u32| at(live, code).copied().unwrap_or(false);
        let mut codes = self.codes.iter();
        self.values
            .retain(|_| codes.next().is_some_and(|&code| is_live(code)));
        self.codes.retain(|&code| is_live(code));
        for code in &mut self.codes {
            *code = at(&moved, *code).copied().unwrap_or(*code);
        }
        moved
    }

    /// Gives back unused capacity.
    fn shrink_to_fit(&mut self) {
        self.values.shrink_to_fit();
        self.codes.shrink_to_fit();
    }
}

/// The element of `items` a code names.
fn at<T>(items: &[T], code: u32) -> Option<&T> {
    items.get(usize::try_from(code).ok()?)
}

/// The element of `items` a code names, to write.
fn place<T>(items: &mut [T], code: u32) -> Option<&mut T> {
    items.get_mut(usize::try_from(code).ok()?)
}

/// The codes of every slot position of `W`-slot signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotCodes<const W: usize> {
    /// One dictionary per slot position.
    columns: Vec<Column>,
    /// Codes held when the dictionary was last settled.
    settled: usize,
}

impl<const W: usize> Default for SlotCodes<W> {
    fn default() -> Self {
        Self {
            columns: vec![Column::default(); W],
            settled: 0,
        }
    }
}

impl<const W: usize> SlotCodes<W> {
    /// Codes held across every slot position.
    #[must_use]
    pub fn len(&self) -> usize {
        self.columns.iter().map(|column| column.values.len()).sum()
    }

    /// Whether no value has been numbered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.columns.iter().all(|column| column.values.is_empty())
    }

    /// The coded form of `signature`.
    pub fn encode(&mut self, signature: &[u32; W]) -> [u32; W] {
        let mut coded = [0; W];
        for ((code, &value), column) in coded.iter_mut().zip(signature).zip(&mut self.columns) {
            *code = column.code_of(value);
        }
        coded
    }

    /// Hands `take` the coded form of each of `signatures`, in order. A
    /// signature shares most slots with the one before it, a node with its
    /// child, so only the slots that differ are looked up.
    pub(crate) fn encode_each(&mut self, signatures: &[[u32; W]], mut take: impl FnMut(&[u32; W])) {
        let Some(first) = signatures.first() else {
            return;
        };
        let mut before = first;
        let mut coded = self.encode(first);
        for signature in signatures {
            let slots = coded.iter_mut().zip(signature).zip(before);
            for (((code, &value), &previous), column) in slots.zip(&mut self.columns) {
                if value != previous {
                    *code = column.code_of(value);
                }
            }
            take(&coded);
            before = signature;
        }
    }

    /// Takes in every value of `other`, in the order it numbered them.
    /// Returns this dictionary's code for each of `other`'s.
    pub fn absorb(&mut self, other: &Self) -> Recoding {
        let columns = self
            .columns
            .iter_mut()
            .zip(&other.columns)
            .map(|(mine, theirs)| {
                let values = theirs.in_code_order();
                values
                    .into_iter()
                    .map(|value| mine.code_of(value))
                    .collect()
            })
            .collect();
        Recoding { columns }
    }

    /// Gives back unused capacity and takes the size held now as the one
    /// growth is judged against.
    pub fn settle(&mut self) {
        self.shrink_to_fit();
        self.settled = self.len();
    }

    /// Gives back unused capacity.
    pub fn shrink_to_fit(&mut self) {
        self.columns.iter_mut().for_each(Column::shrink_to_fit);
    }

    /// Whether enough codes were added since the last [`Self::settle`] that
    /// the ones no signature uses any more are worth sweeping out. Edits
    /// therefore never grow the dictionary without bound.
    #[must_use]
    pub fn has_outgrown(&self) -> bool {
        self.len() > sweep_limit(self.settled, W)
    }

    /// A mark for every code held, none set.
    #[must_use]
    pub fn unmarked(&self) -> LiveCodes {
        LiveCodes {
            columns: self
                .columns
                .iter()
                .map(|column| vec![false; column.values.len()])
                .collect(),
        }
    }

    /// Forgets every code `live` does not mark, then settles. Returns the
    /// new code of each one kept.
    pub fn sweep(&mut self, live: &LiveCodes) -> Recoding {
        let columns = self
            .columns
            .iter_mut()
            .zip(&live.columns)
            .map(|(column, live)| column.keep(live))
            .collect();
        self.settle();
        Recoding { columns }
    }
}

/// The most codes a dictionary settled at `settled` codes over `width` slot
/// positions may hold before it is swept ([LSH-SIGNATURE-SLOT-CODES]).
const fn sweep_limit(settled: usize, width: usize) -> usize {
    settled
        .saturating_mul(2)
        .saturating_add(width.saturating_mul(SWEEP_SLACK_PER_COLUMN))
}

/// Which codes some stored signature uses, per slot position.
#[derive(Debug)]
pub struct LiveCodes {
    /// One flag per code, per slot position.
    columns: Vec<Vec<bool>>,
}

impl LiveCodes {
    /// Marks the codes of one row, given slot by slot.
    pub(crate) fn mark(&mut self, row: impl Iterator<Item = u32>) {
        for (code, column) in row.zip(&mut self.columns) {
            if let Some(flag) = place(column, code) {
                *flag = true;
            }
        }
    }
}

/// The new code of every old one, per slot position.
#[derive(Debug)]
pub struct Recoding {
    /// New codes by old code, per slot position.
    columns: Vec<Vec<u32>>,
}

impl Recoding {
    /// The new form of a coded row.
    pub(crate) fn apply<const W: usize>(&self, row: impl Iterator<Item = u32>) -> [u32; W] {
        let mut moved = [0; W];
        for ((slot, code), column) in moved.iter_mut().zip(row).zip(&self.columns) {
            *slot = at(column, code).copied().unwrap_or(code);
        }
        moved
    }

    /// The largest new code.
    pub(crate) fn largest(&self) -> u32 {
        self.columns.iter().flatten().copied().max().unwrap_or(0)
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::{at, sweep_limit, Column};

    /// [LSH-SIGNATURE-SLOT-CODES] Over arbitrary values, two codes are
    /// equal exactly when the values are, codes count up from zero in first
    /// appearance order, and nothing leaks.
    #[kani::proof]
    #[kani::unwind(4)]
    fn slot_codes_are_equal_exactly_when_values_are() {
        let [first, second, third]: [u32; 3] = kani::any();
        let mut column = Column::default();
        assert_eq!(column.code_of(first), 0);
        let of_second = column.code_of(second);
        assert_eq!(of_second, u32::from(first != second));
        let of_third = column.code_of(third);
        assert_eq!(of_third == 0, third == first);
        assert_eq!(of_third == of_second, third == second);
        assert!(of_third <= 2);
        assert_eq!(column.code_of(first), 0);
    }

    /// [LSH-SIGNATURE-SLOT-CODES] Sweeping any subset of codes keeps the
    /// rest apart, numbers them without gaps, and leaks nothing.
    #[kani::proof]
    #[kani::unwind(4)]
    fn swept_slot_codes_stay_distinct_and_dense() {
        let values = [30, 10, 20];
        let mut column = Column::default();
        for value in values {
            let _code = column.code_of(value);
        }
        let live: [bool; 3] = kani::any();
        let moved = column.keep(&live);
        let kept = live.iter().filter(|&&flag| flag).count();
        assert_eq!(column.values.len(), kept);
        assert_eq!(column.codes.len(), kept);
        for (code, (value, flag)) in (0_u32..).zip(values.into_iter().zip(live)) {
            if flag {
                assert_eq!(Some(&column.code_of(value)), at(&moved, code));
            }
        }
        assert_eq!(column.values.len(), kept);
    }

    /// [LIVE-SCHEDULER-HEAP-PROVED] A dictionary that is swept whenever it
    /// outgrows its limit never exceeds twice what was in use at the last
    /// sweep, plus a fixed allowance, whatever the edits.
    #[kani::proof]
    fn sweep_limit_bounds_the_dictionary() {
        let (settled, width): (u32, u16) = (kani::any(), kani::any());
        let (settled, width) = (settled as usize, usize::from(width));
        assert_eq!(sweep_limit(settled, width), 2 * settled + 16 * width);
    }
}

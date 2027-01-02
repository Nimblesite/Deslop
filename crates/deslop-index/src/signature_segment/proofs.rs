//! Kani proofs that stored signatures never leak
//! ([LSH-SIGNATURE-SLOT-CODES], [LIVE-SCHEDULER-HEAP-PROVED]).
//!
//! Codes depend only on which values are equal
//! (`slot_codes_are_equal_exactly_when_values_are`), so two signatures have
//! two cases, equal and different, and each operation is run on fixed values
//! of them. All run with CBMC's memory-leak check, which proves that each
//! block allocated is freed by the end. That reads return the right slots is
//! covered by the slot-code proofs and the unit tests.

use super::{SignatureSegment, SlotCodes};

/// One signature of one slot.
type Raw = [u32; 1];

/// A signature.
const SEVEN: Raw = [7];
/// A signature that differs from [`SEVEN`].
const NINE: Raw = [9];

/// Requires `segment` to hold `records` records over `distinct` rows with
/// no spare room.
fn assert_held(segment: &SignatureSegment<1>, records: usize, distinct: usize) {
    assert_eq!(segment.len(), records);
    assert_eq!(segment.distinct(), distinct);
    assert_eq!(segment.rows.capacity(), distinct);
}

/// Builds a segment of `plain` and requires `distinct` rows.
fn build(plain: &[Raw], distinct: usize) {
    let mut codes = SlotCodes::default();
    let segment = SignatureSegment::from_signatures(&mut codes, plain);
    assert_held(&segment, plain.len(), distinct);
}

/// Repeats share a row.
#[kani::proof]
#[kani::unwind(4)]
fn segment_of_equal_signatures_leaks_nothing() {
    build(&[SEVEN, SEVEN], 1);
}

/// Different signatures stay apart, widening the first row on the way.
#[kani::proof]
#[kani::unwind(4)]
fn segment_of_different_signatures_leaks_nothing() {
    build(&[SEVEN, NINE], 2);
}

/// Removing one of two different records keeps the other.
#[kani::proof]
#[kani::unwind(4)]
fn removed_record_leaks_nothing() {
    let mut codes = SlotCodes::default();
    let mut segment = SignatureSegment::from_signatures(&mut codes, &[SEVEN, NINE]);
    segment.drain(0..1);
    assert_held(&segment, 1, 1);
}

/// A sweep keeps the stored signature and forgets the code no
/// signature uses.
#[kani::proof]
#[kani::unwind(4)]
fn swept_segment_leaks_nothing() {
    let mut codes = SlotCodes::default();
    let _numbered = codes.encode(&NINE);
    let mut segment = SignatureSegment::from_signatures(&mut codes, &[SEVEN]);
    let mut live = codes.unmarked();
    segment.mark(&mut live);
    segment.recode(&codes.sweep(&live));
    assert_held(&segment, 1, 1);
    assert_eq!(codes.len(), 1);
}

/// Inserts one signature, whose code is 0, before `stored`, and requires
/// `distinct` rows. The stored row is given as a code, so the proof spends
/// its budget on the insertion and not on building a segment first.
fn insert_before(stored: Option<u32>, distinct: usize) {
    let mut codes = SlotCodes::default();
    let mut segment = SignatureSegment::default();
    if let Some(code) = stored {
        segment.rows.push(&[code]);
        segment.ids.push(0);
    }
    let records = segment.len() + 1;
    segment.splice(0, &mut codes, &[SEVEN]);
    assert_eq!(segment.len(), records);
    assert_eq!(segment.distinct(), distinct);
}

/// An empty segment takes its first record.
#[kani::proof]
#[kani::unwind(4)]
fn insert_into_empty_segment_leaks_nothing() {
    insert_before(None, 1);
}

/// A repeat of the stored signature shares its row.
#[kani::proof]
#[kani::unwind(4)]
fn inserted_repeat_leaks_nothing() {
    insert_before(Some(0), 1);
}

/// A different signature gets its own row, widened to match the stored one.
#[kani::proof]
#[kani::unwind(4)]
fn inserted_different_signature_leaks_nothing() {
    insert_before(Some(1), 2);
}

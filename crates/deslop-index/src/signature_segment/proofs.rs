//! Kani proofs that stored signatures are exact and never leak
//! ([LSH-SIGNATURE-SLOT-CODES], [LIVE-SCHEDULER-HEAP-PROVED]).
//!
//! Codes depend only on which values are equal
//! (`slot_codes_are_equal_exactly_when_values_are`), so these harnesses run
//! every way three signatures can equal one another rather than every value.
//! All run with CBMC's memory-leak check, which also proves that each block
//! allocated on any path is freed by the end of it.

use super::{SignatureSegment, SlotCodes};

/// One signature of one slot.
type Raw = [u32; 1];

/// The five ways three signatures can equal one another.
const PATTERNS: [[Raw; 3]; 5] = [
    [[7], [7], [7]],
    [[7], [7], [9]],
    [[7], [9], [7]],
    [[9], [7], [7]],
    [[5], [9], [7]],
];

/// Runs `check` on each pattern; Kani explores every choice.
fn for_any_pattern(check: impl Fn([Raw; 3])) {
    let chosen: u8 = kani::any();
    for (position, pattern) in (0_u8..).zip(PATTERNS) {
        if chosen == position {
            check(pattern);
        }
    }
}

/// Requires any two records of `segment` to agree exactly when their
/// signatures are equal, and the segment to hold each distinct signature at
/// least once, no row without a record, and no spare room.
fn assert_exact(segment: &SignatureSegment<1>, plain: &[Raw]) {
    assert_eq!(segment.len(), plain.len());
    for (left, value) in plain.iter().enumerate() {
        for (right, other) in plain.iter().enumerate() {
            let rows = segment.get(left).zip(segment.get(right));
            assert!(rows.is_some_and(|(l, r)| l.agreements(r) == u32::from(value == other)));
        }
    }
    assert_eq!(segment.rows.capacity(), segment.distinct());
    for row in 0..segment.distinct() {
        let named = |id: &u32| usize::try_from(*id) == Ok(row);
        assert!(segment.ids.iter().any(named));
    }
}

/// A built segment answers for each record as its own signature would.
#[kani::proof]
#[kani::unwind(6)]
fn built_segment_is_exact_and_leaks_nothing() {
    for_any_pattern(|plain| {
        let mut codes = SlotCodes::default();
        assert_exact(
            &SignatureSegment::from_signatures(&mut codes, &plain),
            &plain,
        );
    });
}

/// Replacing either record leaves the other exact, and nothing of the
/// replaced one behind.
#[kani::proof]
#[kani::unwind(6)]
fn edited_segment_is_exact_and_leaks_nothing() {
    for_any_pattern(|[first, second, fresh]| {
        let mut codes = SlotCodes::default();
        let mut segment = SignatureSegment::from_signatures(&mut codes, &[first, second]);
        if kani::any() {
            segment.drain(0..1);
            assert_exact(&segment, &[second]);
            segment.splice(0, &mut codes, &[fresh]);
            assert_exact(&segment, &[fresh, second]);
        } else {
            segment.drain(1..2);
            assert_exact(&segment, &[first]);
            segment.splice(1, &mut codes, &[fresh]);
            assert_exact(&segment, &[first, fresh]);
        }
    });
}

/// A sweep keeps every stored signature exact and forgets the code no
/// signature uses.
#[kani::proof]
#[kani::unwind(6)]
fn swept_segment_is_exact_and_leaks_nothing() {
    for_any_pattern(|[gone, kept, other]| {
        let mut codes = SlotCodes::default();
        let _numbered = codes.encode(&gone);
        let mut segment = SignatureSegment::from_signatures(&mut codes, &[kept, other]);
        let mut live = codes.unmarked();
        segment.mark(&mut live);
        segment.recode(&codes.sweep(&live));
        assert_exact(&segment, &[kept, other]);
        assert_eq!(codes.len(), 1 + usize::from(kept != other));
    });
}

//! A stored segment answers exactly as a plain signature list does,
//! through every append, insert, removal, merge and sweep
//! ([LSH-SIGNATURE-INTERN], [LSH-SIGNATURE-SLOT-CODES]).

use super::{SegmentBuilder, SignatureSegment, SlotCodes, NARROW_MAX};

/// Slots per signature, enough that rows differ in some and share others.
const WIDTH: usize = 8;
/// Distinct signature values the generated lists draw from, so most
/// records repeat an earlier one.
const DISTINCT_VALUES: u64 = 7;
/// Records in the generated list.
const RECORDS: usize = 600;
/// Edits applied to both the segment and the plain model.
const EDITS: u32 = 200;
/// Largest run one edit inserts or removes.
const MAX_RUN: u64 = 9;
/// Seed of the deterministic generator.
const SEED: u64 = 0x9e37_79b9_7f4a_7c15;

/// One signature as it is built.
type Raw = [u32; WIDTH];
/// Codes for test signatures.
type Codes = SlotCodes<WIDTH>;
/// A segment of test signatures.
type Segment = SignatureSegment<WIDTH>;

/// Deterministic xorshift64, below `bound`; zero when `bound` is zero.
fn below(state: &mut u64, bound: u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    state.checked_rem(bound).unwrap_or(0)
}

/// The next list position below `bound`.
fn position(state: &mut u64, bound: usize) -> usize {
    usize::try_from(below(state, u64::try_from(bound).unwrap_or(0))).unwrap_or(0)
}

/// Signature number `value`: neighbours share half their slots.
fn signature(value: u32) -> Raw {
    let mut slots = [value.wrapping_mul(0x9E37_79B1); WIDTH];
    for slot in slots.iter_mut().step_by(2) {
        *slot = value / 2;
    }
    slots
}

/// `count` signatures drawn from `values` distinct ones.
fn drawn(state: &mut u64, count: usize, values: u64) -> Vec<Raw> {
    (0..count)
        .map(|_| signature(u32::try_from(below(state, values)).unwrap_or(0)))
        .collect()
}

/// Requires `segment` to hold exactly `plain`: every record's row is the
/// code of its own signature, slot by slot, and any two records agree in as
/// many slots as their signatures do.
fn assert_holds(segment: &Segment, codes: &Codes, plain: &[Raw], step: &str) {
    assert_eq!(segment.len(), plain.len(), "{step}: records");
    let mut again = codes.clone();
    for (within, raw) in plain.iter().enumerate() {
        let expected = again.encode(raw);
        let stored = segment.get(within).map(super::widened);
        assert_eq!(stored, Some(expected), "{step}: record {within}");
    }
    assert_eq!(again.len(), codes.len(), "{step}: every value was coded");
    let first = segment.get(0).zip(plain.first());
    for ((stored, raw), within) in first.into_iter().cycle().zip(0..plain.len()) {
        let other = segment.get(within).zip(plain.get(within));
        let agreeing = other.map(|(row, value)| {
            let same = raw.iter().zip(value).filter(|(l, r)| l == r).count();
            (usize::try_from(stored.agreements(row)).ok(), Some(same))
        });
        assert!(
            agreeing.is_some_and(|(stored, plain)| stored == plain),
            "{step}: records 0 and {within} agree in {agreeing:?} slots"
        );
    }
    assert!(segment.get(plain.len()).is_none(), "{step}: past the end");
}

/// Distinct signatures in `plain`.
fn distinct(plain: &[Raw]) -> usize {
    plain.iter().collect::<std::collections::HashSet<_>>().len()
}

#[test]
fn a_segment_reads_back_every_record_and_stores_each_distinct_signature_once() {
    let mut state = SEED;
    let plain = drawn(&mut state, RECORDS, DISTINCT_VALUES);
    let mut codes = Codes::default();
    assert!(codes.is_empty());
    let segment = Segment::from_signatures(&mut codes, &plain);
    assert_holds(&segment, &codes, &plain, "built");
    assert_eq!(segment.distinct(), 7, "600 records over 7 values store 7");
    assert_eq!(segment.row_bytes(), 7 * WIDTH * 2, "two bytes a slot");
    assert!(!segment.is_empty());
    assert!(!codes.is_empty());
    assert!(Segment::default().is_empty());
}

#[test]
fn inserts_and_removals_match_a_plain_list_and_store_each_signature_once() {
    let mut state = SEED;
    let mut plain = drawn(&mut state, RECORDS, DISTINCT_VALUES);
    let mut codes = Codes::default();
    let mut segment = Segment::from_signatures(&mut codes, &plain);
    for edit in 0..EDITS {
        let run = position(&mut state, 9);
        let at = position(&mut state, plain.len().saturating_add(1));
        if edit % 2 == 0 {
            // Half the run is new to the segment, half repeats a value.
            let fresh = signature(edit.saturating_add(100));
            let mut incoming = vec![fresh; run];
            incoming.extend(drawn(&mut state, run, MAX_RUN));
            drop(plain.splice(at..at, incoming.clone()));
            segment.splice(at, &mut codes, &incoming);
        } else {
            let stop = at.saturating_add(run.saturating_mul(3)).min(plain.len());
            drop(plain.drain(at..stop));
            segment.drain(at..stop);
        }
        assert_holds(&segment, &codes, &plain, &format!("edit {edit}"));
        assert_eq!(segment.distinct(), distinct(&plain), "edit {edit}");
        assert_eq!(segment.rows.capacity(), segment.distinct(), "edit {edit}");
    }
    segment.drain(0..plain.len());
    assert!(segment.is_empty());
    assert_eq!(segment.distinct(), 0, "an emptied segment keeps no row");
    assert_eq!(segment.rows.capacity(), 0, "nor room for one");
}

#[test]
fn shards_merged_in_order_code_exactly_as_one_pass_does() {
    let mut state = SEED;
    let plain = drawn(&mut state, RECORDS, 90);
    let mut whole = Codes::default();
    let single = Segment::from_signatures(&mut whole, &plain);
    for shard_len in [1, 7, 100, RECORDS] {
        let mut merged = Codes::default();
        let mut at = 0;
        for chunk in plain.chunks(shard_len) {
            let mut own = Codes::default();
            let mut builder = SegmentBuilder::default();
            for file in chunk.chunks(3) {
                builder.extend(&mut own, file);
            }
            assert_eq!(builder.distinct(), distinct(chunk));
            let mut segment = builder.finish();
            segment.recode(&merged.absorb(&own));
            assert_holds(&segment, &merged, chunk, "merged shard");
            for within in 0..segment.len() {
                assert_eq!(
                    segment.get(within).map(super::widened),
                    single.get(at).map(super::widened),
                    "record {at} has one code whatever the shard size"
                );
                at += 1;
            }
        }
        assert_eq!(merged.len(), whole.len());
    }
}

#[test]
fn a_code_past_two_bytes_widens_the_segment_and_loses_nothing() {
    let narrow: Vec<Raw> = (0..=NARROW_MAX).map(|value| [value * 3; WIDTH]).collect();
    let mut codes = Codes::default();
    let mut segment = Segment::from_signatures(&mut codes, &narrow);
    assert_eq!(
        segment.row_bytes(),
        narrow.len() * WIDTH * 2,
        "still narrow"
    );
    let one_more = [[u32::MAX; WIDTH]];
    let mut other = Segment::from_signatures(&mut codes, &one_more);
    assert_eq!(other.row_bytes(), WIDTH * 4, "code 65,536 needs four bytes");
    segment.splice(1, &mut codes, &one_more);
    assert_eq!(segment.row_bytes(), (narrow.len() + 1) * WIDTH * 4);
    let mut plain = narrow;
    plain.insert(1, one_more[0]);
    for (within, raw) in plain.iter().enumerate().step_by(997) {
        let expected = codes.encode(raw);
        assert_eq!(segment.get(within).map(super::widened), Some(expected));
    }
    let across = segment.get(1).zip(other.get(0));
    assert!(across.is_some_and(|(l, r)| l.is_same(r)));
    let differing = segment.get(0).zip(other.get(0));
    assert!(differing.is_some_and(|(l, r)| l.agreements(r) == 0));
    // A merge that moves a narrow shard's codes past two bytes widens it.
    let mut own = Codes::default();
    let mut late = Segment::from_signatures(&mut own, &[[1; WIDTH], [0; WIDTH]]);
    assert_eq!(late.row_bytes(), 2 * WIDTH * 2);
    late.recode(&codes.absorb(&own));
    assert_eq!(late.row_bytes(), 2 * WIDTH * 4);
    assert!(late
        .get(1)
        .zip(segment.get(0))
        .is_some_and(|(l, r)| l.is_same(r)));
    other.drain(0..1);
    assert!(other.is_empty());
}

#[test]
fn endless_new_values_never_grow_the_dictionary_past_its_limit() {
    let mut codes = Codes::default();
    let kept = drawn(&mut { SEED }, RECORDS, 40);
    let mut segment = Segment::from_signatures(&mut codes, &kept);
    codes.settle();
    let settled = codes.len();
    let limit = settled * 2 + WIDTH * 16;
    let mut sweeps = 0;
    for round in 0..2_000_u32 {
        let fresh = [signature(round + 1_000)];
        segment.splice(5, &mut codes, &fresh);
        segment.drain(5..6);
        if codes.has_outgrown() {
            let mut live = codes.unmarked();
            segment.mark(&mut live);
            segment.recode(&codes.sweep(&live));
            sweeps += 1;
            assert_eq!(codes.len(), settled, "only the values in use stay");
            assert!(!codes.has_outgrown());
            assert_holds(&segment, &codes, &kept, "after a sweep");
        }
        assert!(codes.len() <= limit, "round {round}: {}", codes.len());
    }
    assert!(sweeps > 1, "the dictionary was swept {sweeps} times");
    assert_holds(&segment, &codes, &kept, "after every round");
}

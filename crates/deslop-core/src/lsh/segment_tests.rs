//! A stored segment answers exactly as a plain signature list does,
//! through every append, insert and removal ([LSH-SIGNATURE-INTERN]).

use super::{Signature, SignatureSegment, SIGNATURE_LEN};

/// Distinct signature values the generated lists draw from, so most
/// records repeat an earlier one.
const DISTINCT_VALUES: u32 = 7;
/// Records in the generated list.
const RECORDS: usize = 600;
/// Edits applied to both the segment and the plain model.
const EDITS: usize = 200;
/// Largest run one edit inserts or removes.
const MAX_RUN: usize = 9;
/// Seed of the deterministic generator.
const SEED: u64 = 0x9e37_79b9_7f4a_7c15;

/// Deterministic xorshift64.
fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// The next value below `bound`; zero when `bound` is zero.
fn below(state: &mut u64, bound: u64) -> u64 {
    next(state).checked_rem(bound).unwrap_or(0)
}

/// The next list position below `bound`.
fn below_len(state: &mut u64, bound: usize) -> usize {
    usize::try_from(below(state, u64::try_from(bound).unwrap_or(0))).unwrap_or(0)
}

/// A signature whose every slot is `value`.
fn signature(value: u32) -> Signature {
    [value; SIGNATURE_LEN]
}

/// `count` signatures drawn from `values` distinct ones.
fn drawn(state: &mut u64, count: usize, values: u32) -> Vec<Signature> {
    (0..count)
        .map(|_| signature(u32::try_from(below(state, u64::from(values))).unwrap_or(0)))
        .collect()
}

/// The segment's records, read back one by one and by iteration.
fn read_back(segment: &SignatureSegment) -> (Vec<Signature>, Vec<Signature>) {
    let by_index = (0..segment.len())
        .filter_map(|within| segment.get(within).copied())
        .collect();
    (by_index, segment.iter().copied().collect())
}

#[test]
fn a_segment_reads_back_every_record_and_stores_each_distinct_signature_once() {
    let mut state = SEED;
    let plain = drawn(&mut state, RECORDS, DISTINCT_VALUES);
    let segment = SignatureSegment::from_signatures(plain.clone());
    let (by_index, by_iteration) = read_back(&segment);
    assert_eq!(by_index, plain);
    assert_eq!(by_iteration, plain);
    assert_eq!(segment.len(), RECORDS);
    assert!(!segment.is_empty());
    assert_eq!(
        segment.distinct(),
        usize::try_from(DISTINCT_VALUES).unwrap_or(0),
        "600 records over 7 values store 7 signatures"
    );
    assert_eq!(segment.get(RECORDS), None, "no record past the end");
    assert!(SignatureSegment::default().is_empty());
}

#[test]
fn inserts_and_removals_match_a_plain_list_and_never_store_more_than_it_would() {
    let mut state = SEED;
    let mut plain = drawn(&mut state, RECORDS, DISTINCT_VALUES);
    let mut segment = SignatureSegment::from_signatures(plain.clone());
    for edit in 0..EDITS {
        let run = below_len(&mut state, MAX_RUN);
        let at = below_len(&mut state, plain.len().saturating_add(1));
        if edit % 2 == 0 {
            // Fresh values: an edit brings signatures no record held before.
            let fresh = u32::try_from(edit)
                .unwrap_or(0)
                .saturating_add(DISTINCT_VALUES);
            let incoming = vec![signature(fresh); run];
            drop(plain.splice(at..at, incoming.clone()));
            segment.splice(at, incoming);
        } else {
            let stop = at
                .saturating_add(run.saturating_mul(MAX_RUN))
                .min(plain.len());
            drop(plain.drain(at..stop));
            segment.drain(at..stop);
        }
        let (by_index, by_iteration) = read_back(&segment);
        assert_eq!(by_index, plain, "edit {edit}");
        assert_eq!(by_iteration, plain, "edit {edit}");
        assert!(
            segment.distinct() <= plain.len().max(1),
            "edit {edit}: {} stored for {} records",
            segment.distinct(),
            plain.len()
        );
    }
    segment.drain(0..plain.len());
    assert!(segment.is_empty());
    assert_eq!(
        segment.distinct(),
        0,
        "an emptied segment keeps no signature"
    );
}

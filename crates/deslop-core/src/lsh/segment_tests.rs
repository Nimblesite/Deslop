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

/// Number of per-file batches fed into one segment during a cold-shard merge.
const SHARD_BATCHES: usize = 64;
/// Distinct signatures per batch.
const BATCH_RECORDS: usize = 3;
/// Repeated signatures spliced in the zero-reallocation test.
const REPEATED_SPLICE_LEN: usize = 3;

/// Builds one synthetic file batch of `BATCH_RECORDS` distinct signatures.
fn distinct_batch(batch: usize) -> Vec<Signature> {
    let base = u32::try_from(batch.saturating_mul(BATCH_RECORDS)).unwrap_or(0);
    (0..BATCH_RECORDS)
        .map(|offset| signature(base.saturating_add(u32::try_from(offset).unwrap_or(0))))
        .collect()
}

#[test]
fn extend_uses_amortised_growth_and_matches_from_signatures() {
    let mut built = SignatureSegment::default();
    let mut plain = Vec::new();
    let mut reallocs = 0_usize;
    let mut last_ptr = built.pool_ptr();
    for batch in 0..SHARD_BATCHES {
        let incoming = distinct_batch(batch);
        plain.extend(incoming.iter().copied());
        built.extend(incoming);
        if built.pool_ptr() != last_ptr {
            reallocs = reallocs.saturating_add(1);
            last_ptr = built.pool_ptr();
        }
    }
    assert!(
        reallocs < SHARD_BATCHES / 2,
        "extend must grow geometrically across batches ({reallocs}/{SHARD_BATCHES})"
    );
    built.shrink_to_fit();
    let direct = SignatureSegment::from_signatures(plain.clone());
    assert_eq!(read_back(&built), read_back(&direct));
    assert_eq!(built.distinct(), plain.len());
    assert_eq!(built.pool_capacity(), built.distinct());
}

#[test]
fn splice_with_known_signatures_does_not_reallocate_pool() {
    let mut state = SEED;
    let initial = drawn(&mut state, RECORDS, DISTINCT_VALUES);
    let mut segment = SignatureSegment::from_signatures(initial);
    let pool_ptr = segment.pool_ptr();
    let pool_cap = segment.pool_capacity();
    let repeated = vec![signature(0), signature(1), signature(2)];
    segment.splice(RECORDS / 2, repeated);
    assert_eq!(segment.pool_ptr(), pool_ptr);
    assert_eq!(segment.pool_capacity(), pool_cap);
    assert_eq!(segment.len(), RECORDS.saturating_add(REPEATED_SPLICE_LEN));
}

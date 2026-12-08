//! Single-pass parallel LSH band scanning and parallel live-row resolution
//! for incremental re-pairing ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS]).
//!
//! Replaces 32 sequential corpus scans (one per LSH band) with one parallel
//! pass that reads each signature once into cache and tests every active
//! band's first-row bloom filter before building full band keys.

use std::{
    collections::{BTreeMap, HashSet},
    hash::BuildHasher,
    num::NonZeroUsize,
    ops::Range,
};

use super::{dirty_band_keys, first_row, EditedCorpus, SourcedKey, SourcedPairs};
use crate::{
    lsh::{band_key, BandKey, SignatureLookup, SignatureSlot, BANDS, ROWS_PER_BAND},
    pair::{candidates::builder::PairBuilder, CandidatePair},
};

/// Minimum signatures per worker to shard the single-pass dirty-band scan.
const BAND_SCAN_SHARD_MIN: NonZeroUsize = match NonZeroUsize::new(16_384) {
    Some(floor) => floor,
    None => NonZeroUsize::MIN,
};
/// Signatures claimed per chunk during parallel dirty-band scanning.
const BAND_SCAN_CHUNK: usize = 8_192;
/// Minimum live rows per worker to shard candidate pair reconstruction.
const ADMIT_SHARD_MIN: NonZeroUsize = match NonZeroUsize::new(8_192) {
    Some(floor) => floor,
    None => NonZeroUsize::MIN,
};
/// Live rows claimed per chunk during parallel candidate pair reconstruction.
const ADMIT_CHUNK: usize = 4_096;
/// 64-bit words in each band's 4096-bit first-row bloom filter (512 B/band).
const BLOOM_WORDS: usize = 64;
/// Multiplicative hash constant for spreading `SignatureSlot` bits into 12 bits.
const BLOOM_MIX: u64 = 0x9E37_79B9_7F4A_7C15;
/// Shift leaving the top 12 bits of a 64-bit mixed value (`0..4096`).
const BLOOM_SHIFT: u32 = 52;
/// Bit mask for the bit index inside one 64-bit bloom word.
const BLOOM_BIT_MASK: u64 = 63;
/// Shift dividing a 12-bit bloom position by 64 to select its word.
const BLOOM_WORD_SHIFT: u32 = 6;

/// One active LSH band's dirty keys with a fast first-row bloom filter.
struct BandFilter {
    /// Band index `0..BANDS`.
    band: usize,
    /// First row offset `band * ROWS_PER_BAND` inside each signature.
    row: usize,
    /// 4096-bit bloom mask over `first_rows` for fast L1-resident rejection.
    bloom: [u64; BLOOM_WORDS],
    /// Exact first-row values present in `dirty`.
    first_rows: HashSet<SignatureSlot>,
    /// Dirty band keys for this band.
    dirty: HashSet<BandKey>,
}

impl BandFilter {
    /// Builds a filter for `band`, returning `None` when no keys are dirty.
    fn new<S: BuildHasher>(
        corpus: &EditedCorpus<'_, S>,
        band: usize,
        changed: &[usize],
    ) -> Option<Self> {
        let dirty = dirty_band_keys(corpus, band, changed);
        if dirty.is_empty() {
            return None;
        }
        let first_rows: HashSet<SignatureSlot> = dirty.iter().filter_map(first_row).collect();
        let mut bloom = [0_u64; BLOOM_WORDS];
        for &slot in &first_rows {
            let (word, mask) = bloom_slot(slot);
            if let Some(entry) = bloom.get_mut(word) {
                *entry |= mask;
            }
        }
        Some(Self {
            band,
            row: band.saturating_mul(ROWS_PER_BAND),
            bloom,
            first_rows,
            dirty,
        })
    }

    /// True when `slot` passes the bloom filter and sits in `first_rows`.
    fn matches_first_row(&self, slot: SignatureSlot) -> bool {
        let (word, mask) = bloom_slot(slot);
        self.bloom.get(word).is_some_and(|bits| (bits & mask) != 0)
            && self.first_rows.contains(&slot)
    }
}

/// Maps `slot` to `(word_index, bit_mask)` inside a 4096-bit bloom filter.
fn bloom_slot(slot: SignatureSlot) -> (usize, u64) {
    let bits = u64::from(slot).wrapping_mul(BLOOM_MIX) >> BLOOM_SHIFT;
    let word = usize::from(u16::try_from(bits >> BLOOM_WORD_SHIFT).unwrap_or(0));
    let mask = 1_u64 << (bits & BLOOM_BIT_MASK);
    (word, mask)
}

/// One matched `(filter_idx, key, signature_index)` hit from a chunk scan.
type BandHit = (usize, BandKey, usize);
/// Per-band dirty groups returned by [`collect_dirty_band_groups`].
pub(super) type BandGroups = Vec<(usize, Vec<Vec<usize>>)>;

/// Collects dirty band groups for every band in one parallel pass over
/// `corpus.signatures`, preserving exact ascending band and member order.
pub(super) fn collect_dirty_band_groups<S: BuildHasher + Sync>(
    corpus: &EditedCorpus<'_, S>,
    changed: &[usize],
) -> Result<BandGroups, crate::CoreError> {
    let filters: Vec<BandFilter> = (0..BANDS)
        .filter_map(|band| BandFilter::new(corpus, band, changed))
        .collect();
    if filters.is_empty() || corpus.signatures.is_empty() {
        return Ok(Vec::new());
    }
    let hits = scan_all_signatures(corpus.signatures, &filters)?;
    Ok(assemble_band_groups(&filters, hits))
}

/// Scans `0..signatures.len()` once across the persistent pool when large.
fn scan_all_signatures(
    signatures: &dyn SignatureLookup,
    filters: &[BandFilter],
) -> Result<Vec<BandHit>, crate::CoreError> {
    let total = signatures.len();
    let workers = crate::shard::worker_count(total, BAND_SCAN_SHARD_MIN);
    if workers <= 1 {
        return Ok(scan_range(0..total, signatures, filters));
    }
    let ranges: Vec<Range<usize>> = (0..total)
        .step_by(BAND_SCAN_CHUNK)
        .map(|start| start..start.saturating_add(BAND_SCAN_CHUNK).min(total))
        .collect();
    let (chunks, _states) = crate::shard::map_chunks(
        ranges.chunks(1),
        workers,
        || (),
        |(), chunk: &[Range<usize>]| {
            chunk
                .first()
                .map_or_default(|range| scan_range(range.clone(), signatures, filters))
        },
    )?;
    Ok(chunks.into_iter().flatten().collect())
}

/// Scans one contiguous index slice against every active band filter.
fn scan_range(
    range: Range<usize>,
    signatures: &dyn SignatureLookup,
    filters: &[BandFilter],
) -> Vec<BandHit> {
    let mut hits = Vec::new();
    for index in range {
        let Some(signature) = signatures.signature(index) else {
            continue;
        };
        for (filter_idx, filter) in filters.iter().enumerate() {
            let Some(&slot) = signature.get(filter.row) else {
                continue;
            };
            if filter.matches_first_row(slot) {
                let key = band_key(signature, filter.band);
                if filter.dirty.contains(&key) {
                    hits.push((filter_idx, key, index));
                }
            }
        }
    }
    hits
}

/// Groups ordered hits into deterministic per-band member lists.
fn assemble_band_groups(
    filters: &[BandFilter],
    hits: Vec<BandHit>,
) -> Vec<(usize, Vec<Vec<usize>>)> {
    let mut per_band: Vec<BTreeMap<BandKey, Vec<usize>>> =
        (0..filters.len()).map(|_| BTreeMap::new()).collect();
    for (filter_idx, key, index) in hits {
        if let Some(groups) = per_band.get_mut(filter_idx) {
            groups.entry(key).or_default().push(index);
        }
    }
    filters
        .iter()
        .zip(per_band)
        .map(|(filter, groups)| (filter.band, groups.into_values().collect()))
        .collect()
}

/// Rebuilds [`CandidatePair`] entries for every surviving `(left, right, mask)`
/// row, sharded across the persistent pool in exact row order.
pub(super) fn resolve_live_rows<S: BuildHasher + Sync>(
    rows: &[SourcedKey],
    builder: &PairBuilder<'_, S>,
) -> Result<SourcedPairs, crate::CoreError> {
    let workers = crate::shard::worker_count(rows.len(), ADMIT_SHARD_MIN);
    if workers <= 1 {
        let (pairs, sources) = resolve_chunk(rows, builder);
        return Ok(SourcedPairs { pairs, sources });
    }
    let (chunks, _states) = crate::shard::map_chunks(
        rows.chunks(ADMIT_CHUNK),
        workers,
        || (),
        |(), chunk: &[SourcedKey]| resolve_chunk(chunk, builder),
    )?;
    let mut pairs = Vec::with_capacity(rows.len());
    let mut sources = Vec::with_capacity(rows.len());
    for (chunk_pairs, chunk_sources) in chunks {
        pairs.extend(chunk_pairs);
        sources.extend(chunk_sources);
    }
    Ok(SourcedPairs { pairs, sources })
}

/// Resolves one contiguous slice of surviving rows through `builder.admit`.
fn resolve_chunk<S: BuildHasher>(
    rows: &[SourcedKey],
    builder: &PairBuilder<'_, S>,
) -> (Vec<CandidatePair>, Vec<u64>) {
    rows.iter()
        .filter_map(|&(left, right, mask)| builder.admit((left, right)).map(|pair| (pair, mask)))
        .unzip()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap, HashSet};

    use super::*;
    use crate::{
        ast::ByteRange,
        fingerprint::Fingerprint,
        lsh::{Signature, SignatureIndex, SIGNATURE_LEN},
        pair::candidates::delta::RetiredKeys,
        state::{FileId, FileRegistry},
    };

    /// Proves parallel single-pass band scanning matches serial per-band
    /// scanning in exact band, key, and member-index order above the shard floor.
    #[test]
    fn parallel_band_scan_preserves_exact_serial_group_order() -> Result<(), crate::CoreError> {
        const TOTAL: usize = 33_000;
        let mut registry = FileRegistry::new();
        let first_file = registry.register("file_0.rs".into());
        let mut file_ids = vec![first_file];
        file_ids.extend((1..8).map(|idx| registry.register(format!("file_{idx}.rs").into())));
        let signatures_owned: Vec<Signature> = (0..TOTAL)
            .map(|idx| {
                let bucket = u32::try_from(idx % 64).unwrap_or(0);
                let mut sig = [0_u32; SIGNATURE_LEN];
                for (slot, val) in sig.iter_mut().enumerate() {
                    let s = u32::try_from(slot).unwrap_or(0);
                    *val = bucket.wrapping_mul(31).wrapping_add(s);
                }
                sig
            })
            .collect();
        let fingerprints: Vec<Fingerprint> = (0..TOTAL)
            .map(|idx| Fingerprint {
                hash: [0_u8; 32],
                file_id: file_ids
                    .get(idx % file_ids.len())
                    .copied()
                    .unwrap_or(first_file),
                byte_range: ByteRange { start: 0, end: 10 },
                node_count: 10,
            })
            .collect();
        let index = SignatureIndex::from_slice(&signatures_owned);
        let file_languages: HashMap<FileId, &'static str> = HashMap::new();
        let changed_files: HashSet<FileId> = file_ids.first().copied().into_iter().collect();
        let retired = RetiredKeys::default();
        let corpus = EditedCorpus {
            fingerprints: &fingerprints,
            signatures: &index,
            file_languages: &file_languages,
            changed: &changed_files,
            retired: &retired,
        };
        let changed: Vec<usize> = vec![0, 1, 7, 15, 63];
        let parallel = collect_dirty_band_groups(&corpus, &changed)?;
        let serial: BandGroups = (0..BANDS)
            .filter_map(|band| {
                let dirty = dirty_band_keys(&corpus, band, &changed);
                if dirty.is_empty() {
                    return None;
                }
                let mut groups: BTreeMap<BandKey, Vec<usize>> = BTreeMap::new();
                for (i, sig) in signatures_owned.iter().enumerate() {
                    let key = band_key(sig, band);
                    if dirty.contains(&key) {
                        groups.entry(key).or_default().push(i);
                    }
                }
                Some((band, groups.into_values().collect()))
            })
            .collect();
        assert_eq!(
            parallel, serial,
            "parallel band scan must match serial order bit-for-bit"
        );
        assert!(
            parallel.iter().any(|(_, groups)| !groups.is_empty()),
            "test must exercise non-empty dirty band groups"
        );
        Ok(())
    }
}

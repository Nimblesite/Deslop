//! `MinHash` + banded LSH for Type-3 candidate discovery.
//!
//! Implements the token LSH stage of [FUSED-SIGNALS-THREE-LAYER] and the
//! second pass of [DECISION-TYPE3-TWO-PASS]. Computes a deterministic
//! `MinHash` signature over k-grams of normalised node kinds and splits the
//! signature into `BANDS × ROWS_PER_BAND` bands; pairs of fingerprints
//! sharing at least one identical band are returned as candidate Type-3
//! clones ([`banding`]). Jaccard similarity is estimated from the full
//! signatures.
//!
//! `MinHash` signature construction uses `blake3` so two different processes
//! produce identical signatures given the same input — a prerequisite for
//! caching per [PRINCIPLES-LONG-RUNNING-DAEMON]. Band keys preserve their four
//! rows directly because those rows already fill the 32-byte bucket key.

mod banding;

pub(crate) use banding::{band_key, emit_sorted_star, equal_run_end};
pub use banding::{for_each_band_collision, for_each_band_collision_in_band, BandCollisionSource};

/// Signature length. Product of [`BANDS`] and [`ROWS_PER_BAND`]; a 128-length
/// signature gives a band-collision probability curve that starts rising
/// sharply near Jaccard = 0.5 and saturates by 0.85 — a reasonable operating
/// point for Type-3 recall without flooding the candidate set with false
/// positives.
pub const SIGNATURE_LEN: usize = 128;
/// Number of LSH bands. Higher values recall more but produce more
/// candidates per bucket.
pub const BANDS: usize = 32;
/// Rows per band. `BANDS * ROWS_PER_BAND == SIGNATURE_LEN` must hold.
pub const ROWS_PER_BAND: usize = 4;

/// Sentinel used when a k-gram set is empty (i.e. the subtree is smaller
/// than `k` tokens). Saturates at `u64::MAX` so downstream min-comparisons
/// treat the feature as "infinitely far."
const EMPTY_HASH_SENTINEL: u64 = u64::MAX;

/// One stored `MinHash` slot: the low 32 bits of the slot's 64-bit
/// minimum ([LSH-SIGNATURE-SLOT-WIDTH]). Two slots whose 64-bit minima
/// differ agree here with probability 2⁻³², so band collisions and
/// Jaccard estimates are those of the 64-bit draw at half the memory.
pub type SignatureSlot = u32;

/// `MinHash` signature for one subtree, as stored and compared.
/// Fixed-length array to avoid per-call allocation in the hot loop.
pub type Signature = [SignatureSlot; SIGNATURE_LEN];

/// One stored signature, borrowed: a [`Signature`]'s slots, or their exact
/// short codes ([LSH-SIGNATURE-SLOT-CODES]).
pub type StoredSignature<'a> = deslop_index::SlotRow<'a, SIGNATURE_LEN>;

/// A stored run of signatures ([LSH-SIGNATURE-INTERN]).
pub type SignatureSegment = deslop_index::SignatureSegment<SIGNATURE_LEN>;

/// A [`SignatureSegment`] under construction.
pub(crate) type SegmentBuilder = deslop_index::SegmentBuilder<SIGNATURE_LEN>;

/// The dictionary one corpus's stored signatures share
/// ([LSH-SIGNATURE-SLOT-CODES]).
pub type SlotCodes = deslop_index::SlotCodes<SIGNATURE_LEN>;

/// The 64-bit `MinHash` a signature is built and folded in; stored only
/// after [`narrow`] ([LSH-SIGNATURE-SLOT-WIDTH]).
pub(crate) type WideSignature = [u64; SIGNATURE_LEN];

/// Bytes in one band key: its rows, little-endian.
pub(crate) const BAND_KEY_LEN: usize = ROWS_PER_BAND * size_of::<SignatureSlot>();

/// One band's rows as an exact hash-map key.
pub(crate) type BandKey = [u8; BAND_KEY_LEN];

/// The all-zero signature — the neutral stand-in tests use for a
/// fingerprint whose signature was never built.
#[cfg(test)]
pub(crate) const ZEROED_SIGNATURE: Signature = [0; SIGNATURE_LEN];

/// A borrowed, positionally-indexed view over a signature population
/// stored as contiguous segments ([PERF-FLUTTER-TODO-MEMORY]).
///
/// A corpus-scale build parses files in parallel shards; requiring one
/// contiguous signature vector would force an ordered merge that
/// momentarily holds the whole multi-GB population twice. Segments —
/// each shard's signatures, concatenated in shard order — give the same
/// positional index space (`0..len`) with zero merging, and every
/// consumer reads through this view.
pub struct SignatureIndex<'a> {
    /// The segments, in index order. Owned reference list so a view can
    /// be built from a locally assembled set of segments.
    segments: Vec<SegmentRef<'a>>,
    /// Cumulative start offset per segment; `offsets[k]` is the global
    /// index where segment `k` begins.
    offsets: Vec<usize>,
}

/// One segment of a [`SignatureIndex`]: a plain slice, or a stored
/// segment that holds each distinct signature once
/// ([LSH-SIGNATURE-INTERN]).
#[derive(Clone, Copy)]
enum SegmentRef<'a> {
    /// One signature per record, contiguous.
    Plain(&'a [Signature]),
    /// One pool position per record.
    Interned(&'a SignatureSegment),
}

impl<'a> SegmentRef<'a> {
    /// Records in the segment.
    fn len(self) -> usize {
        match self {
            Self::Plain(slice) => slice.len(),
            Self::Interned(segment) => segment.len(),
        }
    }

    /// The signature of the record at `within`.
    fn get(self, within: usize) -> Option<StoredSignature<'a>> {
        match self {
            Self::Plain(slice) => slice.get(within).map(StoredSignature::from),
            Self::Interned(segment) => segment.get(within),
        }
    }
}

impl std::fmt::Debug for SignatureIndex<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignatureIndex")
            .field("signatures", &self.len())
            .finish()
    }
}

impl<'a> SignatureIndex<'a> {
    /// Builds the view over plain `segments`, precomputing the offsets.
    #[must_use]
    pub fn from_segments(segments: impl IntoIterator<Item = &'a [Signature]>) -> Self {
        Self::over(segments.into_iter().map(SegmentRef::Plain).collect())
    }

    /// Builds the view over stored `segments` ([LSH-SIGNATURE-INTERN]).
    #[must_use]
    pub fn from_stored(segments: impl IntoIterator<Item = &'a SignatureSegment>) -> Self {
        Self::over(segments.into_iter().map(SegmentRef::Interned).collect())
    }

    /// The view over `segments`, with each segment's start offset.
    fn over(segments: Vec<SegmentRef<'a>>) -> Self {
        let mut offsets = Vec::with_capacity(segments.len().saturating_add(1));
        let mut running = 0_usize;
        offsets.push(0);
        for segment in &segments {
            running = running.saturating_add(segment.len());
            offsets.push(running);
        }
        Self { segments, offsets }
    }

    /// Every signature with its global index, in index order.
    pub(crate) fn each(&self) -> impl Iterator<Item = (usize, StoredSignature<'a>)> + '_ {
        self.segments
            .iter()
            .zip(&self.offsets)
            .flat_map(|(segment, &start)| {
                (0..segment.len()).filter_map(move |within| {
                    Some((start.saturating_add(within), segment.get(within)?))
                })
            })
    }

    /// Builds the view over a single contiguous slice — the natural
    /// shape for tests and small corpora with no sharding.
    #[must_use]
    pub fn from_slice(slice: &'a [Signature]) -> Self {
        Self::from_segments([slice])
    }

    /// Total signatures across every segment.
    #[must_use]
    pub fn len(&self) -> usize {
        self.offsets.last().copied().unwrap_or(0)
    }

    /// Whether the population is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The signature at global `index`, or `None` past the end.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<StoredSignature<'_>> {
        let segment = self
            .offsets
            .partition_point(|&start| start <= index)
            .saturating_sub(1);
        let start = self.offsets.get(segment).copied().unwrap_or(0);
        self.segments
            .get(segment)
            .and_then(|stored| stored.get(index.saturating_sub(start)))
    }
}

/// Random-access signature reads over a population, whatever backs it
/// ([PERF-FLUTTER-TODO-MEMORY]). Today every implementor is a resident
/// segment view; the indirection is the seam a future non-resident
/// backing would implement — with the caveat that the banding and
/// pair-gate consumers read the population ~10⁸ times on a
/// corpus-scale run, so any such backing must serve reads at memory
/// speed and lend a reference rather than copy. A signature is a
/// kilobyte, and the cluster-signal stage alone asked for 32 million of
/// them on the Flutter corpus ([PERF-FLUTTER-TODO-PAIRS]); handing back
/// a borrow rather than filling a caller buffer removes 32 GB of
/// memcpy from that stage without changing a single measured value.
pub trait SignatureLookup: Sync {
    /// The type's name, for `Debug`.
    fn kind(&self) -> &'static str {
        "SignatureLookup"
    }

    /// Total signatures in the population.
    fn len(&self) -> usize;

    /// Whether the population is empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The signature at `index`, or `None` when the population has no
    /// such position.
    fn signature(&self, index: usize) -> Option<StoredSignature<'_>>;
}

impl std::fmt::Debug for dyn SignatureLookup + '_ {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.kind())
    }
}

impl SignatureLookup for SignatureIndex<'_> {
    fn kind(&self) -> &'static str {
        "SignatureIndex"
    }

    fn len(&self) -> usize {
        SignatureIndex::len(self)
    }

    fn signature(&self, index: usize) -> Option<StoredSignature<'_>> {
        self.get(index)
    }
}

/// Computes a [`Signature`] for a set of k-grams of normalised node kinds.
/// Deterministic: given the same input it always returns the same output,
/// across processes and architectures.
///
/// Uses blake3 XOF to derive all 128 slot values from a single hash call
/// per k-gram — 128× fewer hasher allocations than the naïve seeded approach.
#[must_use]
pub fn minhash_signature(kgrams: &[&[&'static str]]) -> Signature {
    narrow(&minhash_wide(kgrams))
}

/// The 64-bit `MinHash` of `kgrams`, before narrowing; the form
/// signatures fold in ([PIPELINE-SIGNATURE-FOLD]).
pub(crate) fn minhash_wide(kgrams: &[&[&'static str]]) -> WideSignature {
    let mut signature: WideSignature = [EMPTY_HASH_SENTINEL; SIGNATURE_LEN];
    let mut expanded = [0u8; SIGNATURE_LEN * 8];
    for gram in kgrams {
        let gram_bytes = kgram_bytes(gram);
        let mut hasher = blake3::Hasher::new();
        let _ = hasher.update(&gram_bytes);
        hasher.finalize_xof().fill(&mut expanded);
        for (slot, chunk) in signature.iter_mut().zip(expanded.as_chunks::<8>().0) {
            let candidate = u64::from_le_bytes(*chunk);
            if candidate < *slot {
                *slot = candidate;
            }
        }
    }
    signature
}

/// The stored signature of a 64-bit `MinHash`: each slot's low 32 bits
/// ([LSH-SIGNATURE-SLOT-WIDTH]).
#[must_use]
pub(crate) fn narrow(wide: &WideSignature) -> Signature {
    wide.map(low_bits)
}

/// The low 32 bits of `value`.
fn low_bits(value: u64) -> SignatureSlot {
    let [first, second, third, fourth, ..] = value.to_le_bytes();
    SignatureSlot::from_le_bytes([first, second, third, fourth])
}

/// Returns Jaccard similarity estimate in `[0.0, 1.0]` between two
/// signatures. Exact equality counts; sentinel-vs-sentinel slots count as
/// agreement because they both mean "the set was empty" and agreement is
/// still the correct answer (both sets contained no features).
#[must_use]
pub fn estimate_jaccard(left: StoredSignature<'_>, right: StoredSignature<'_>) -> f64 {
    f64::from(left.agreements(right)) / f64::from(u32::try_from(SIGNATURE_LEN).unwrap_or(u32::MAX))
}

/// Flattens a k-gram into a byte buffer with a nul separator so
/// `["a","bc"]` and `["ab","c"]` hash differently.
fn kgram_bytes(gram: &[&'static str]) -> Vec<u8> {
    let mut buffer: Vec<u8> = Vec::new();
    for token in gram {
        buffer.extend_from_slice(token.as_bytes());
        buffer.push(0);
    }
    buffer
}

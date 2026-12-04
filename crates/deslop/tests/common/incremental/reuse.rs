//! The `fingerprint corpus built` reuse counters
//! ([PIPELINE-INCREMENTAL-ANALYSIS-REUSE]) and their assertions.

use super::*;

/// The `fingerprint corpus built` counters for one pass — the
/// structured observable [PIPELINE-INCREMENTAL-ANALYSIS-REUSE] is
/// judged by. Timing assertions are banned, so reuse is proven by
/// these counts and never by a stopwatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReuseCounters {
    /// Files the corpus loop walked.
    pub(crate) files_processed: u64,
    /// Fingerprints the pass carries in total.
    pub(crate) fingerprints: u64,
    /// Files served from the on-disk parse store.
    pub(crate) cache_hits: u64,
    /// Files that missed and were parsed from source.
    pub(crate) cache_misses: u64,
    /// Signatures constructed from token streams this pass.
    pub(crate) signatures_built: u64,
    /// Signatures attached from the parse store this pass.
    pub(crate) signatures_reused: u64,
}

impl ReuseCounters {
    /// Parses the single `fingerprint corpus built` event out of a run's
    /// log body.
    pub(crate) fn from_log(log_body: &str) -> Result<Self> {
        let line = corpus_event_line(log_body)?;
        Ok(Self {
            files_processed: event_field(&line, "files_processed")?,
            fingerprints: event_field(&line, "fingerprints")?,
            cache_hits: event_field(&line, "cache_hits")?,
            cache_misses: event_field(&line, "cache_misses")?,
            signatures_built: event_field(&line, "signatures_built")?,
            signatures_reused: event_field(&line, "signatures_reused")?,
        })
    }

    /// Every invariant that must hold on **every** pass, warm or cold.
    ///
    /// Conservation is the load-bearing one: each fingerprint carries
    /// exactly one signature, either built this pass or attached from
    /// the store. A pass that loses or double-counts signatures breaks
    /// the positional 1:1 binding the LSH stage relies on, so it is
    /// checked everywhere rather than in one place.
    pub(crate) fn assert_invariants(&self, label: &str) {
        assert_eq!(
            self.signatures_built.saturating_add(self.signatures_reused),
            self.fingerprints,
            "{label}: every fingerprint must carry exactly one signature — \
             built + reused must equal the fingerprint count: {self:?}"
        );
        assert!(
            self.fingerprints > 0,
            "{label}: a corpus that fingerprints nothing asserts nothing: {self:?}"
        );
    }

    /// Asserts the store served exactly `hits` files and re-parsed
    /// exactly `misses`, and that the two account for every processed
    /// file.
    pub(crate) fn assert_cache(&self, hits: u64, misses: u64, label: &str) {
        assert_eq!(
            (self.cache_hits, self.cache_misses),
            (hits, misses),
            "{label}: event (cache_hits, cache_misses): {self:?}"
        );
        assert_eq!(
            self.cache_hits.saturating_add(self.cache_misses),
            self.files_processed,
            "{label}: every processed file must either hit or miss the store: {self:?}"
        );
    }

    /// Asserts exactly `built` signatures were constructed and exactly
    /// `reused` attached from the store.
    pub(crate) fn assert_signatures(&self, built: u64, reused: u64, label: &str) {
        assert_eq!(
            (self.signatures_built, self.signatures_reused),
            (built, reused),
            "{label}: event (signatures_built, signatures_reused): {self:?}"
        );
    }

    /// Asserts the pass never consulted the store — `--no-incremental`
    /// or the `[analysis] incremental = false` config opt-out
    /// ([CONFIG-INCREMENTAL-OPTOUT]). Hits and misses are both exactly
    /// zero and every signature is built from token streams. The
    /// store-on conservation rule of [`Self::assert_cache`]
    /// (`hits + misses == files_processed`) deliberately does not apply:
    /// a store that is never consulted accounts for no file at all.
    pub(crate) fn assert_store_disabled(&self, label: &str) {
        assert_eq!(
            (self.cache_hits, self.cache_misses),
            (0, 0),
            "{label}: a disabled store must never hit or miss: {self:?}"
        );
        assert_signatures_disabled(self, label);
    }
}

/// The signature half of [`ReuseCounters::assert_store_disabled`], split
/// out to keep the method under the function-size limit.
fn assert_signatures_disabled(events: &ReuseCounters, label: &str) {
    events.assert_signatures(events.fingerprints, 0, label);
    assert!(
        events.files_processed > 0,
        "{label}: a pass that processed no files proves nothing about the \
         store being disabled: {events:?}"
    );
}

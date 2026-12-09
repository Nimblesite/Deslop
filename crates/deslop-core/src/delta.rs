//! Report diff between two analysis generations.
//!
//! Implements the delta half of [LIVE-DELTA]: a pure projection over
//! two [`Report`] snapshots (or a compact [`DeltaBaseline`] and a new
//! [`Report`]) that exploits stable cluster ids
//! ([PIPELINE-CLUSTER-EXACT] / [PIPELINE-RANK-WORST-FIRST] assign the
//! id from the smallest member's hash) to classify every cluster as
//! added, removed, or updated. Subscribers (LSP, MCP, VSIX) consume
//! deltas instead of full snapshots so update traffic stays small when
//! one file changes in a repo with thousands of clusters.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
};

use serde::Serialize;

// `ReportDelta` is generated from `docs/models/live-ipc.td` by
// `scripts/typediagram/generate.mjs`. The data shape lives in
// `crate::wire_generated`; the `between`/`is_empty` impls stay here.
pub use crate::wire_generated::ReportDelta;
use crate::{
    report::{Report, ReportCluster},
    wire_generated::LiteralFinding,
};

/// Canonical 32-byte digest of a serialized wire cluster or literal finding.
type WireDigest = [u8; 32];

/// Compact per-generation baseline retained for [`ReportDelta`] history
/// ([LIVE-DELTA-HISTORY]).
///
/// Stores only each cluster and literal finding's stable id mapped to a
/// canonical BLAKE3 digest of its complete wire form, releasing the full
/// [`Report`] payload immediately instead of pinning multiple full reports
/// in RAM across live edits.
#[derive(Debug, Clone)]
pub struct DeltaBaseline {
    /// Stable cluster id -> canonical digest of every wire [`ReportCluster`] field.
    clusters: DigestTable,
    /// Stable literal-finding id -> canonical digest of every wire [`LiteralFinding`] field.
    literals: DigestTable,
}

impl DeltaBaseline {
    /// Compacts `report` into a minimal sorted id-to-digest baseline covering
    /// every wire field of every cluster and literal finding.
    ///
    /// Returns `None` only if wire serialisation fails (which cannot happen for
    /// the closed integer/string/bool wire types, and degrades safely to a
    /// restatement if it ever did).
    #[must_use]
    pub fn from_report(report: &Report) -> Option<Self> {
        Some(Self {
            clusters: DigestTable::build(&report.clusters, cluster_id)?,
            literals: DigestTable::build(&report.literal_findings, literal_id)?,
        })
    }
}

/// Flat sorted id-to-digest table: two contiguous allocations total per table,
/// avoiding per-entry heap fragmentation and pinning no full payloads.
#[derive(Debug, Clone)]
struct DigestTable {
    /// Concatenated UTF-8 ids indexed by `(offset, len)` in `entries`.
    ids: String,
    /// `(offset, len, digest)` sorted lexicographically by id slice.
    entries: Vec<(usize, usize, WireDigest)>,
}

impl DigestTable {
    /// Builds a sorted id-to-digest table with last-wins semantics for duplicate ids.
    fn build<'a, T: Serialize>(items: &'a [T], id: fn(&'a T) -> &'a str) -> Option<Self> {
        let total_bytes: usize = items.iter().map(|item| id(item).len()).sum();
        let mut ids = String::with_capacity(total_bytes);
        let mut entries = Vec::with_capacity(items.len());
        for item in items {
            let key = id(item);
            let offset = ids.len();
            ids.push_str(key);
            entries.push((offset, key.len(), wire_digest(item)?));
        }
        // Reverse before stable sort + dedup so duplicate ids match BTreeMap's last-wins rule.
        entries.reverse();
        entries
            .sort_by(|left, right| slice(&ids, left.0, left.1).cmp(slice(&ids, right.0, right.1)));
        entries
            .dedup_by(|left, right| slice(&ids, left.0, left.1) == slice(&ids, right.0, right.1));
        Some(Self { ids, entries })
    }

    /// Looks up the canonical digest for `key` in `O(log N)` without allocating.
    fn get(&self, key: &str) -> Option<&WireDigest> {
        let index = self
            .entries
            .binary_search_by(|&(offset, len, _)| slice(&self.ids, offset, len).cmp(key))
            .ok()?;
        self.entries.get(index).map(|(_, _, digest)| digest)
    }

    /// Iterates every stored id in deterministic lexicographic order.
    fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .map(|&(offset, len, _)| slice(&self.ids, offset, len))
    }
}

/// Safe slice lookup into a `DigestTable`'s id arena without direct indexing.
fn slice(arena: &str, offset: usize, len: usize) -> &str {
    arena
        .get(offset..offset.saturating_add(len))
        .unwrap_or_default()
}

/// `io::Write` sink streaming canonical wire bytes directly into `blake3::Hasher`.
struct DigestSink(blake3::Hasher);

impl Write for DigestSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _hasher = self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Computes a deterministic 32-byte BLAKE3 digest over every wire field of `value`.
///
/// Uses the generated `Serialize` implementation so every field added to
/// `docs/models/live-ipc.td` is covered automatically without a hand-written list.
fn wire_digest<T: Serialize>(value: &T) -> Option<WireDigest> {
    let mut sink = DigestSink(blake3::Hasher::new());
    serde_json::to_writer(&mut sink, value).ok()?;
    Some(*sink.0.finalize().as_bytes())
}

impl ReportDelta {
    /// Builds the delta between two snapshots. A `None` `prev` means
    /// "before any analysis" — every cluster in `next` appears under
    /// `clusters_added` and `from_generation` is `0`.
    ///
    /// Order of clusters in `clusters_added` and `clusters_updated`
    /// matches their order in `next.clusters`, which is worst-first
    /// per [PIPELINE-RANK-WORST-FIRST]. `clusters_removed` is sorted
    /// by id so the wire representation is deterministic for diff
    /// testing.
    #[must_use]
    pub fn between(prev: Option<(u64, &Report)>, to_generation: u64, next: &Report) -> Self {
        let from_generation = prev.map_or(0, |(generation, _)| generation);
        let prev_clusters = prev.map_or_default(|(_, report)| by_id(&report.clusters, cluster_id));
        let (clusters_added, clusters_removed, clusters_updated) = diff_by_id(
            &next.clusters,
            cluster_id,
            prev_clusters.keys().copied(),
            |key, next_item| {
                prev_clusters
                    .get(key)
                    .map(|old| clusters_equal(old, next_item))
            },
        );
        let prev_literals =
            prev.map_or_default(|(_, report)| by_id(&report.literal_findings, literal_id));
        let (literal_findings_added, literal_findings_removed, literal_findings_updated) =
            diff_by_id(
                &next.literal_findings,
                literal_id,
                prev_literals.keys().copied(),
                |key, next_item| prev_literals.get(key).map(|old| *old == next_item),
            );
        assemble_delta(
            from_generation,
            to_generation,
            next,
            (clusters_added, clusters_removed, clusters_updated),
            (
                literal_findings_added,
                literal_findings_removed,
                literal_findings_updated,
            ),
        )
    }

    /// Builds the delta from a compact [`DeltaBaseline`] to `next`
    /// ([LIVE-DELTA], [LIVE-DELTA-HISTORY]).
    ///
    /// Produces the exact same wire delta as [`ReportDelta::between`] without
    /// retaining historical [`Report`] payloads in memory.
    #[must_use]
    pub fn between_baseline(
        prev: Option<(u64, &DeltaBaseline)>,
        to_generation: u64,
        next: &Report,
    ) -> Self {
        let Some((from_generation, baseline)) = prev else {
            return Self::between(None, to_generation, next);
        };
        let clusters = diff_against_table(&baseline.clusters, &next.clusters, cluster_id);
        let literals = diff_against_table(&baseline.literals, &next.literal_findings, literal_id);
        assemble_delta(from_generation, to_generation, next, clusters, literals)
    }

    /// Returns `true` when the delta carries no cluster changes. Used
    /// by the scheduler to decide whether to fire a `report/changed`
    /// notification ([LIVE-NOTIFICATIONS]) — a generation whose only
    /// change is cache stats is not user-visible.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.clusters_added.is_empty()
            && self.clusters_removed.is_empty()
            && self.clusters_updated.is_empty()
            && self.literal_findings_added.is_empty()
            && self.literal_findings_removed.is_empty()
            && self.literal_findings_updated.is_empty()
    }
}

/// Diffs `next_items` against a compact [`DigestTable`] baseline.
fn diff_against_table<'a, T: Clone + Serialize>(
    table: &DigestTable,
    next_items: &'a [T],
    id: fn(&'a T) -> &'a str,
) -> (Vec<T>, Vec<String>, Vec<T>) {
    diff_by_id(next_items, id, table.keys(), |key, next_item| {
        table
            .get(key)
            .map(|old| wire_digest(next_item).is_some_and(|digest| digest == *old))
    })
}

/// Shared classification kernel: splits `next_items` into `(added, removed, updated)`
/// against `prev_keys` and an equality predicate `prev_matches(id, next_item)`.
fn diff_by_id<'a, 'b, T: Clone>(
    next_items: &'a [T],
    id: fn(&'a T) -> &'a str,
    prev_keys: impl Iterator<Item = &'b str>,
    prev_matches: impl Fn(&str, &T) -> Option<bool>,
) -> (Vec<T>, Vec<String>, Vec<T>) {
    let mut added = Vec::new();
    let mut updated = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for item in next_items {
        let key = id(item);
        let _inserted = seen.insert(key);
        match prev_matches(key, item) {
            None => added.push(item.clone()),
            Some(false) => updated.push(item.clone()),
            Some(true) => {}
        }
    }
    let mut removed: Vec<String> = prev_keys
        .filter(|key| !seen.contains(*key))
        .map(str::to_owned)
        .collect();
    removed.sort_by(|left, right| cmp_str(left, right));
    (added, removed, updated)
}

/// Lexicographic ordering helper for deterministic removed-id sorting.
fn cmp_str(left: &str, right: &str) -> Ordering {
    left.cmp(right)
}

/// Packs classified cluster and literal diffs with `next`'s metadata into [`ReportDelta`].
fn assemble_delta(
    from_generation: u64,
    to_generation: u64,
    next: &Report,
    clusters: (Vec<ReportCluster>, Vec<String>, Vec<ReportCluster>),
    literals: (Vec<LiteralFinding>, Vec<String>, Vec<LiteralFinding>),
) -> ReportDelta {
    ReportDelta {
        from_generation,
        to_generation,
        clusters_added: clusters.0,
        clusters_removed: clusters.1,
        clusters_updated: clusters.2,
        literal_findings_added: literals.0,
        literal_findings_removed: literals.1,
        literal_findings_updated: literals.2,
        metrics: next.metrics.clone(),
        routing: next.routing,
        cache_stats: next.cache_stats,
        tool_version: next.tool_version.clone(),
        analysed_buffers: None,
    }
}

/// A cluster's stable id.
fn cluster_id(cluster: &ReportCluster) -> &str {
    cluster.id.as_str()
}

/// A literal finding's stable id.
fn literal_id(finding: &LiteralFinding) -> &str {
    finding.id.as_str()
}

/// The entries keyed by `id`, for the delta's before/after joins.
fn by_id<'a, T>(entries: &'a [T], id: fn(&'a T) -> &'a str) -> BTreeMap<&'a str, &'a T> {
    entries.iter().map(|entry| (id(entry), entry)).collect()
}

/// Returns `true` when two clusters with the same id are the same
/// cluster, field for field.
///
/// [`ReportCluster`] derives [`PartialEq`] in the generated wire module,
/// so the comparison covers every field the wire carries, and a field
/// added to `docs/models/live-ipc.td` is covered the day it lands.
fn clusters_equal(left: &ReportCluster, right: &ReportCluster) -> bool {
    left == right
}

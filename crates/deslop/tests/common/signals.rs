//! Final-contract assertion vocabulary shared by the accuracy suites
//! ([PIPELINE-CLUSTER-CLOSURE], [RANK-MASS-SUM]).
//!
//! Cluster-level signals, buckets, and evidence verdicts were removed
//! from the report wire by the mass-only cutover: admission evidence is
//! pair-scoped, and cluster surfaces carry cluster facts and mass only.
//! The honest shape-only/act-now bucket sets are gone with the routing
//! table; suites that still read a cluster signal fail fast on
//! [`super::signal`]'s quarantine panic until migrated to
//! admission/visibility + mass/membership.

use std::{collections::BTreeSet, path::Path, sync::Arc};

use anyhow::anyhow;
use deslop_core::{
    embedding::{test_support::StubProvider, EmbeddingMode},
    live::AnalysisSession,
    report::{PairComparison, PairComparisonParams, PairEndpoint},
};
use serde_json::Value;

use super::{
    cluster_covers_files, cluster_file_set, cluster_id, clusters, field, occurrence_is_hidden,
    occurrence_texts, occurrences, row_for_path, Result,
};

/// Asserts `cluster` carries `rank` and `kind`: the identity every
/// top-offender pin reads off its finding before anything else.
pub(crate) fn assert_rank_and_kind(cluster: &Value, rank: u64, kind: &str) {
    assert_eq!(field(cluster, "rank").as_u64(), Some(rank), "{cluster:#}");
    assert_eq!(field(cluster, "kind").as_str(), Some(kind), "{cluster:#}");
}

/// The top-ranked visible cluster, or an actionable test error.
pub(crate) fn top_visible_cluster<'a>(report: &'a Value, fixture_name: &str) -> Result<&'a Value> {
    clusters(report)
        .first()
        .ok_or_else(|| anyhow!("{fixture_name} must produce at least one cluster"))
}

/// The wire contract every renamed/near-miss clone must satisfy
/// ([PIPELINE-CLUSTER-CLOSURE]): admitted and mass-honest, no pair-only
/// surface on the cluster, and — the byte-level truth the deleted
/// `structural`/`token_jaccard` axes used to proxy — the occurrences
/// slice to *differing* source bytes. A Merkle-equal fragment selected in
/// place of the enclosing view would slice to identical bytes and fail
/// here, which is exactly the gh #408/#427 recall hole.
pub(crate) fn assert_admitted_rename_cluster(
    scan_root: &Path,
    cluster: &Value,
    fixture_name: &str,
    files: &[&str],
    report: &Value,
) -> Result<()> {
    assert_structural_only_contract(cluster, fixture_name);
    assert_no_pair_surface_on_cluster(cluster, fixture_name);
    assert!(
        !has_verbatim_pair(scan_root, cluster)?,
        "{fixture_name}: {files:?} are a rename / near-miss and must slice to \
         differing bytes — a verbatim (byte-identical) reading means the \
         fragment view was selected in place of the enclosing pair, the \
         gh #408 recall hole: {report:#}"
    );
    assert!(
        cluster_covers_files(cluster, files),
        "{fixture_name}: the clone must span {files:?}: {report:#}"
    );
    Ok(())
}

/// Recomputes pair evidence for two explicitly supplied report
/// occurrences, with the embedding pass in `mode` ([`EmbeddingMode::Off`]
/// for structure and tokens alone, [`EmbeddingMode::Required`] to add the
/// deterministic test provider's cosine).
pub(crate) fn compare_pair(
    scan_root: &Path,
    min_nodes: u32,
    left: &Value,
    right: &Value,
    mode: EmbeddingMode,
) -> Result<PairComparison> {
    compare_endpoints_with_mode(
        scan_root,
        min_nodes,
        pair_endpoint(left)?,
        pair_endpoint(right)?,
        mode,
    )
}

/// Compares two exact endpoints without deriving either endpoint from a cluster.
pub(crate) fn compare_endpoints(
    scan_root: &Path,
    min_nodes: u32,
    left: PairEndpoint,
    right: PairEndpoint,
) -> Result<PairComparison> {
    compare_endpoints_with_mode(scan_root, min_nodes, left, right, EmbeddingMode::Off)
}

/// Returns the occurrence for the caller's explicit file choice.
pub(crate) fn occurrence_for_file<'a>(cluster: &'a Value, file: &str) -> Result<&'a Value> {
    row_for_path(occurrences(cluster), file)
        .ok_or_else(|| anyhow!("cluster has no occurrence for {file}: {cluster:#}"))
}

/// Builds one analysis generation and compares only the requested endpoints.
fn compare_endpoints_with_mode(
    scan_root: &Path,
    min_nodes: u32,
    left: PairEndpoint,
    right: PairEndpoint,
    mode: EmbeddingMode,
) -> Result<PairComparison> {
    let provider = Arc::new(StubProvider::new());
    let session = AnalysisSession::new_with_mode(
        scan_root.to_path_buf(),
        min_nodes,
        false,
        None,
        provider,
        mode,
    )?;
    Ok(session.compare_pair(&PairComparisonParams { left, right })?)
}

/// Converts one report occurrence into an exact pair endpoint.
fn pair_endpoint(occurrence: &Value) -> Result<PairEndpoint> {
    let path = occurrence
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("occurrence has no path: {occurrence:#}"))?;
    Ok(PairEndpoint {
        path: path.into(),
        start_byte: endpoint_offset(occurrence, "start_byte")?,
        end_byte: endpoint_offset(occurrence, "end_byte")?,
    })
}

/// Reads one required byte offset from an occurrence.
fn endpoint_offset(occurrence: &Value, field_name: &str) -> Result<usize> {
    occurrence
        .get(field_name)
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow!("occurrence has no numeric {field_name}: {occurrence:#}"))
        .and_then(|value| usize::try_from(value).map_err(Into::into))
}

/// Asserts an exact pair metric without float-equality lint suppression.
pub(crate) fn assert_pair_metric(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= f64::EPSILON,
        "{label}: expected {expected}, got {actual}"
    );
}

/// Scans `fixture_name` and holds every visible cluster to the mass-only
/// wire contract; returns the report.
pub(crate) fn scan_with_clean_clusters(
    fixture_name: &str,
    min_nodes: &str,
    label: &str,
) -> Result<Value> {
    let report = super::scan_dir::run_report_min_nodes(&super::fixture(fixture_name), min_nodes)?;
    for cluster in clusters(&report) {
        assert_no_pair_surface_on_cluster(cluster, label);
        assert_structural_only_contract(cluster, label);
    }
    Ok(report)
}

/// [RANK-MASS-SUM] [PIPELINE-CLUSTER-CLOSURE] Every finding has visible occurrences.
/// Clone mass counts canonical nodes across additional copies; informational findings
/// have zero mass and rank. Stronger similarity checks use explicit pair comparisons.
pub(crate) fn assert_structural_only_contract(cluster: &Value, label: &str) {
    let id = cluster_id(cluster);
    let canonical_nodes = field(cluster, "canonical_node_count").as_u64().unwrap_or(0);
    let occurrence_count = field(cluster, "occurrence_count").as_u64().unwrap_or(0);
    let mass = field(cluster, "mass").as_u64().unwrap_or(0);
    assert!(
        canonical_nodes > 0 && occurrence_count >= 2,
        "{label}: an admitted cluster must carry canonical_node_count and \
         occurrence_count — {id} reports nodes={canonical_nodes} count={occurrence_count}: {cluster:#}"
    );
    assert_eq!(
        mass,
        if crate::common::findings::is_clone_finding(cluster) {
            canonical_nodes.saturating_mul(occurrence_count.saturating_sub(1))
        } else {
            0
        },
        "{label}: clone mass is canonical_node_count × (occurrence_count − 1); \
         informational mass is zero — {id} reports mass={mass} nodes={canonical_nodes} \
         count={occurrence_count}: {cluster:#}"
    );
    assert!(
        !occurrences(cluster).iter().any(occurrence_is_hidden),
        "{label}: a reported cluster must not hide an occurrence behind \
         report_hide — {id}: {cluster:#}"
    );
}

/// One-line dump of everything an accuracy assertion needs to explain
/// itself, so a failure names the actual numbers instead of restating
/// the expectation. Wire fields only: cluster facts + mass
/// ([PIPELINE-CLUSTER-CLOSURE]).
pub(crate) fn signal_dump(cluster: &Value) -> String {
    format!(
        "id={id} rank={rank} mass={mass} nodes={nodes} count={count} total={total} \
         files={files:?}",
        id = cluster_id(cluster),
        rank = field(cluster, "rank").as_u64().unwrap_or(0),
        mass = field(cluster, "mass").as_u64().unwrap_or(0),
        nodes = field(cluster, "canonical_node_count").as_u64().unwrap_or(0),
        count = field(cluster, "occurrence_count").as_u64().unwrap_or(0),
        total = field(cluster, "occurrences_total").as_u64().unwrap_or(0),
        files = cluster_file_set(cluster),
    )
}

/// Zero-based rank of `cluster` inside the ranked report, resolved by
/// identity so two clusters with equal weights can never be confused.
pub(crate) fn rank_of(report: &Value, cluster: &Value) -> Result<usize> {
    clusters(report)
        .iter()
        .position(|candidate| std::ptr::eq(candidate, cluster))
        .ok_or_else(|| anyhow!("cluster is missing from the ranked report: {report:#}"))
}

/// The distinct source slices a cluster's occurrences point at. A
/// single-element set proves byte-identical duplication; anything larger
/// proves the raw content differs.
pub(crate) fn distinct_texts(scan_root: &Path, cluster: &Value) -> Result<BTreeSet<String>> {
    Ok(occurrence_texts(scan_root, cluster)?.into_iter().collect())
}

/// True when at least two of a cluster's occurrences are byte-identical
/// — the proof [FUSED-CONTENT-GATE]'s verbatim guard relies on when it
/// vouches full agreement for a cluster that is not wholly identical.
pub(crate) fn has_verbatim_pair(scan_root: &Path, cluster: &Value) -> Result<bool> {
    let texts = occurrence_texts(scan_root, cluster)?;
    Ok(distinct_texts(scan_root, cluster)?.len() < texts.len())
}

/// Asserts the full **proven-rename** contract ([FUSED-CONTENT-GATE],
/// [TECH-PMATCH-BAKER], `[FUSED-CONTENT-GATE]`) — the mirror of
/// [`assert_structural_only_contract`], and the reason both live here.
///
/// The two contracts described the same signal triple: a maximal Type-2
/// rename and an anchor-poor scaffolding family both rendered
/// `structural = 1.00, token_jaccard = 1.00`, and only the measured
/// content evidence separated them. That evidence, the routing bucket,
/// and the verdict sentence were cluster-surface facts; the mass-only
/// wire removed all of them ([PIPELINE-CLUSTER-CLOSURE]). What a
/// rendered cluster can still prove about a renamed fixture is that it
/// was **admitted** (reported at all — a demoted or dropped rename is
/// a false negative), that every occurrence is **visible**, that its
/// **mass** is the wire formula, and that **no pair-only surface** has
/// crept back onto the cluster to mislabel it. The byte-level half
/// ([`assert_rename_is_not_a_copy`]) survives unchanged: every
/// occurrence must differ in raw bytes, or the fixture proves nothing
/// about renames.
///
/// The same contract holds for a rename **plus an inserted statement**
/// ([FUSED-SHARED-SUBTREE], gh #408): the reported view spans the whole
/// declaration and so includes the insertion, and demanding Merkle
/// exactness there would demand the fragment view — the recall hole #408
/// is filed against.
pub(crate) fn assert_proven_rename_contract(
    scan_root: &Path,
    cluster: &Value,
    label: &str,
) -> Result<()> {
    assert_admission_and_clean_surface(cluster, label);
    assert_rename_is_not_a_copy(scan_root, cluster, label)
}

/// The admission + visibility + mass + no-pair-surface contract every
/// fixture-level suite can still assert on a rendered cluster
/// ([PIPELINE-CLUSTER-CLOSURE], [RANK-MASS-SUM]). Positive, readable
/// numbers first; the negative pin closes the mislabelling path the
/// routing table used to be able to fabricate.
fn assert_admission_and_clean_surface(cluster: &Value, label: &str) {
    assert_structural_only_contract(cluster, label);
    assert_no_pair_surface_on_cluster(cluster, label);
}

/// Asserts a cluster carries none of the pair-only or presentation
/// fields the mass-only wire forbids. A cluster that grows a `signals`
/// block, a bucket, an evidence verdict, a weight, or a category is the
/// mislabelling/fabrication path reopening — the exact failure the old
/// bucket and verdict assertions existed to catch.
pub(crate) fn assert_no_pair_surface_on_cluster(cluster: &Value, label: &str) {
    for field_name in [
        "signals",
        "signal_source",
        "content",
        "evidence_verdict",
        "bucket",
        "category",
        "classification",
        "weight",
        "size",
        "summary",
        "interpretation",
        "language",
    ] {
        assert!(
            cluster.get(field_name).is_none(),
            "{label}: the mass-only wire forbids {field_name} on a cluster — a \
             routing table could fabricate a value through it again: {cluster:#}"
        );
    }
}

/// Occurrence half: every occurrence must differ in raw bytes, or the
/// promotion proves nothing about renames, and none may be hidden — a
/// clone the report will not show is a false negative whatever its
/// bucket says.
fn assert_rename_is_not_a_copy(scan_root: &Path, cluster: &Value, label: &str) -> Result<()> {
    let dump = signal_dump(cluster);
    assert_eq!(
        distinct_texts(scan_root, cluster)?.len(),
        occurrences(cluster).len(),
        "{label}: every occurrence must differ in raw bytes, or this is a \
         Type-1 copy proving nothing about rename evidence — {dump}"
    );
    assert!(
        !occurrences(cluster).iter().any(occurrence_is_hidden),
        "{label}: a proven Type-2 clone may not have a hidden occurrence \
         — {dump}"
    );
    Ok(())
}

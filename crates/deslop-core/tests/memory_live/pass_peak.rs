//! [LIVE-SCHEDULER-HEAP-PASS-PEAK] One saved edit's pass may borrow heap only
//! in proportion to what the session holds, never per worker per corpus
//! fingerprint.
//!
//! The workspace is many near-duplicate classes, so the content gate and copy
//! recovery run across many endpoints. The session is warmed by one edit
//! round, then the peak heap of a single-file edit is read against the heap
//! the session holds at rest.

use std::path::Path;

use anyhow::{Context, Result};
use deslop_core::{embedding::test_support::StubProvider, live::AnalysisSession};
use deslop_test_support::memory_fixture::write_class as write;

use super::{apply, MeasuredWorkspace, ALLOCATOR, MIN_NODES};

/// Classes in the workspace.
const CLASS_COUNT: usize = 160;
/// Distinct loop bodies the classes cycle through, so the corpus holds
/// several families of copies rather than one.
const BODIES: [&str; 4] = [
    "total = total + amount * 2;",
    "total = total - amount * 3;",
    "total = total * amount + 7;",
    "total = total + amount / 5;",
];
/// The body the edited class takes for its one edit.
const EDIT: &str = "total = total + amount * 11;";
/// The most heap one edit's pass may borrow, as a percentage of the heap the
/// session holds at rest ([LIVE-SCHEDULER-HEAP-PASS-PEAK]). This 5 MB
/// session's pass borrows about 2.3 times its resting heap, mostly the
/// fixed cost of re-deriving trees and clusters; per-worker memos sized to
/// the corpus would add a full resting heap per worker.
const MAX_PASS_PEAK_PERCENT: usize = 300;
/// Scale for percentages.
const PERCENT: usize = 100;

/// Name of class `index`.
fn class_name(index: usize) -> String {
    format!("Ledger{index}.cs")
}

/// Writes every class and opens a session over them.
fn seeded(root: &Path) -> Result<AnalysisSession> {
    BODIES
        .iter()
        .cycle()
        .take(CLASS_COUNT)
        .enumerate()
        .try_for_each(|(index, body)| write(root, &class_name(index), body))?;
    let provider = std::sync::Arc::new(StubProvider::new());
    AnalysisSession::new(root.to_path_buf(), MIN_NODES, false, None, provider).context("session")
}

/// Edits the first class to `body` and runs its pass.
fn edit(session: &mut AnalysisSession, root: &Path, body: &str) -> Result<()> {
    let name = class_name(0);
    write(root, &name, body)?;
    apply(session, root, &[name.as_str()])
}

#[test]
fn one_edit_pass_borrows_heap_in_proportion_to_the_session() -> Result<()> {
    let workspace = MeasuredWorkspace::new()?;
    let root = workspace.root();
    let mut session = seeded(root)?;
    let clusters = session.report().clusters.len();
    assert!(
        clusters >= BODIES.len(),
        "{clusters} clusters, want one per body"
    );
    edit(&mut session, root, EDIT)?;
    edit(&mut session, root, BODIES[0])?;
    let resting = ALLOCATOR.current_usage();
    ALLOCATOR.reset_peak_usage();
    edit(&mut session, root, EDIT)?;
    let borrowed = ALLOCATOR.peak_usage().saturating_sub(resting);
    assert_eq!(session.report().files_analysed, CLASS_COUNT);
    assert!(
        borrowed.saturating_mul(PERCENT) <= resting.saturating_mul(MAX_PASS_PEAK_PERCENT),
        "one edit borrowed {borrowed} bytes over a {resting}-byte session: past {MAX_PASS_PEAK_PERCENT}%"
    );
    drop(workspace);
    Ok(())
}

/// [LIVE-DELTA-HISTORY] Replaying a generation borrows its history, even when
/// the snapshot carries a large schema that never appears in the delta.
#[tokio::test]
async fn delta_replay_borrows_the_historical_snapshot() -> Result<()> {
    use deslop_core::live::api::LiveApi;
    use std::sync::Arc;

    const SCHEMA_BYTES: usize = 1024 * 1024;
    const DELTA_HEAP_BUDGET: usize = SCHEMA_BYTES / 16;
    let workspace = MeasuredWorkspace::new()?;
    let service = super::seeded_service(workspace.root())?;
    let session = service.session();
    let generation = session.lock().await.generation();
    let mut snapshot = service.report_get().await;
    assert_eq!(snapshot.files_analysed, super::RESIDENT_FILES.len() + 1);
    Arc::make_mut(&mut snapshot).schema_doc = "x".repeat(SCHEMA_BYTES);
    service.remember_snapshot(generation, snapshot).await;
    write(workspace.root(), super::EDITED_FILE, super::EDITED)?;
    super::apply(
        &mut *session.lock().await,
        workspace.root(),
        &[super::EDITED_FILE],
    )?;
    let resting = ALLOCATOR.current_usage();
    ALLOCATOR.reset_peak_usage();
    let delta = service
        .report_delta(generation)
        .await
        .context("edit delta")?;
    let borrowed = ALLOCATOR.peak_usage().saturating_sub(resting);
    assert_eq!(delta.from_generation, generation);
    assert_eq!(delta.to_generation, generation + 1);
    assert!(
        borrowed < DELTA_HEAP_BUDGET,
        "delta replay allocated {borrowed} bytes"
    );
    drop(workspace);
    Ok(())
}

/// Starts a genuine cache-backed session with an enlarged report to measure.
fn large_cached_session(root: &Path, schema_bytes: usize) -> Result<AnalysisSession> {
    use deslop_core::embedding::EmbeddingMode;

    let session = super::seeded_session(root)?;
    session.persist_seed_cache();
    let path = deslop_core::paths::cache_dir(root).join(deslop_core::live::LIVE_REPORT_FILE_NAME);
    let mut report = (*session.report()).clone();
    report.schema_doc = "x".repeat(schema_bytes);
    serde_json::to_writer(std::fs::File::create(path)?, &report)?;
    AnalysisSession::try_seeded_from_cache(
        root.to_owned(),
        MIN_NODES,
        false,
        None,
        std::sync::Arc::new(StubProvider::new()),
        EmbeddingMode::Off,
    )
    .context("reload the large live seed")
}

/// [LIVE-DELTA-HISTORY] Fixed IDs with larger payloads must keep the same
/// compact history throughout warm-up, replacement and eviction.
#[tokio::test]
async fn history_releases_payloads_on_every_generation() -> Result<()> {
    use deslop_core::live::api::{LiveApi, DELTA_HISTORY_GENERATIONS};

    let workspace = MeasuredWorkspace::new()?;
    let service = super::seeded_service(workspace.root())?;
    let template = service.report_get().await;
    let resting = ALLOCATOR.current_usage();
    for index in 0..=DELTA_HISTORY_GENERATIONS * 2 {
        let generation = u64::try_from(index)?;
        file_large_payload(&service, &template, generation, PAYLOAD_BYTES).await?;
        file_large_payload(&service, &template, generation, PAYLOAD_BYTES * 2).await?;
        let retained = ALLOCATOR.current_usage().saturating_sub(resting);
        assert!(
            retained < PAYLOAD_BYTES / 2,
            "generation {generation} retained {retained} bytes"
        );
    }
    drop(service);
    drop(workspace);
    Ok(())
}

/// Smallest inflated non-ID field. Even one retained field exceeds the budget.
const PAYLOAD_BYTES: usize = 128 * 1024;

/// Exercise both digest tables and a field omitted from deltas. A Weak probe
/// catches whole-report ownership and the caller's allocation count catches copies.
async fn file_large_payload(
    service: &deslop_core::live::LiveService,
    template: &deslop_core::Report,
    generation: u64,
    bytes: usize,
) -> Result<()> {
    use deslop_core::wire_generated::{LiteralFinding, LiteralFindingKind};
    use std::sync::Arc;

    let mut report = template.clone();
    report.schema_doc = "s".repeat(bytes);
    let cluster = report.clusters.first_mut().context("fixture clone")?;
    let occurrence = cluster
        .occurrences
        .first_mut()
        .context("fixture occurrence")?;
    occurrence.path = "p".repeat(bytes).into();
    report.literal_findings.push(LiteralFinding {
        id: "stable-literal".into(),
        kind: LiteralFindingKind::MagicLiteral,
        mass: 1,
        occurrences: Vec::new(),
        constant_name: None,
        literal_value: Some("v".repeat(bytes)),
        canonical_target: None,
    });
    let snapshot = Arc::new(report);
    let weak = Arc::downgrade(&snapshot);
    service.remember_snapshot(generation, snapshot).await;
    assert!(
        weak.upgrade().is_none(),
        "generation {generation} kept its full report"
    );
    Ok(())
}

/// [LIVE-SEED-CACHE] Saving a complete live report borrows only a write buffer.
#[test]
fn saving_a_live_seed_uses_bounded_heap() -> Result<()> {
    const SCHEMA_BYTES: usize = 1024 * 1024;
    const WRITE_HEAP_BUDGET: usize = SCHEMA_BYTES / 8;
    let workspace = MeasuredWorkspace::new()?;
    let root = workspace.root();
    let seeded = large_cached_session(root, SCHEMA_BYTES)?;
    let resting = ALLOCATOR.current_usage();
    ALLOCATOR.reset_peak_usage();
    seeded.persist_seed_cache();
    let borrowed = ALLOCATOR.peak_usage().saturating_sub(resting);
    let path = deslop_core::paths::cache_dir(root).join(deslop_core::live::LIVE_REPORT_FILE_NAME);
    let saved: serde_json::Value =
        serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?;
    drop(workspace);
    assert_eq!(saved, serde_json::to_value(seeded.report().as_ref())?);
    assert!(
        borrowed < WRITE_HEAP_BUDGET,
        "saving the seed borrowed {borrowed} bytes"
    );
    Ok(())
}

/// Terms in the shorter of the two measured sums; the longer holds twice as many.
const SUM_TERMS: usize = 200;
/// Most the doubled snippet may borrow, as a percentage of the shorter one's
/// heap: proportional work doubles, a copy of every nested part quadruples.
const MAX_DOUBLED_PERCENT: usize = 250;

/// A class whose one method adds `terms` long names, so each sum nests inside
/// the next and every one of them is a part of the snippet.
fn nested_sum(terms: usize) -> String {
    let sum = vec!["accumulatedQuarterlyLedgerAmount"; terms].join(" + ");
    super::class_source("Nested", &format!("total = {sum};"))
}

/// Heap one lookup of a `terms`-long sum borrows over the session at rest.
async fn lookup_borrows(service: &deslop_core::live::LiveService, terms: usize) -> Result<usize> {
    use deslop_core::live::{api::LiveApi, FindSimilarInput, FindSimilarRequest};

    let request = FindSimilarRequest {
        input: FindSimilarInput::Snippet {
            snippet: nested_sum(terms),
            language: "csharp".to_owned(),
        },
        max_results: None,
    };
    let _warm = service
        .find_similar(&request)
        .await
        .context("warm lookup")?;
    let resting = ALLOCATOR.current_usage();
    ALLOCATOR.reset_peak_usage();
    let found = service.find_similar(&request).await.context("lookup")?;
    let borrowed = ALLOCATOR.peak_usage().saturating_sub(resting);
    assert!(
        !found.below_min_nodes,
        "{terms} terms hold parts to look up"
    );
    let places: Vec<_> = found
        .existing
        .iter()
        .map(|copy| &copy.occurrence.path)
        .collect();
    assert_eq!(
        places,
        [Path::new("Nested.cs")],
        "the one copy is named once"
    );
    Ok(borrowed)
}

/// [LIVE-SCHEDULER-HEAP-LOOKUP-PEAK] A snippet lookup borrows heap in
/// proportion to the snippet, however deeply its parts nest.
#[tokio::test]
async fn a_nested_snippet_lookup_borrows_heap_in_proportion_to_the_snippet() -> Result<()> {
    let mut borrowed = Vec::new();
    for terms in [SUM_TERMS, SUM_TERMS * 2] {
        let workspace = MeasuredWorkspace::new()?;
        std::fs::write(workspace.root().join("Nested.cs"), nested_sum(terms))?;
        let service = super::seeded_service(workspace.root())?;
        borrowed.push(lookup_borrows(&service, terms).await?);
        drop(workspace);
    }
    let [single, doubled] = borrowed[..] else {
        anyhow::bail!("two lookups were measured");
    };
    assert!(
        doubled.saturating_mul(PERCENT) <= single.saturating_mul(MAX_DOUBLED_PERCENT),
        "doubling the snippet took the borrowed heap from {single} to {doubled} bytes"
    );
    Ok(())
}

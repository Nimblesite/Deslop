//! E2E coverage for the live merge-plan glue ([AUTOFIX-MERGE-MCP]):
//! `live::merge::merge_plan_for` resolves a cluster id against a real
//! `AnalysisSession`, gathers the in-memory inputs, and returns the
//! mechanical plan — or a reasoned refusal, never a partial answer.

use std::sync::Arc;

use anyhow::{Context, Result, anyhow, ensure};
use deslop_core::{
    NoopProvider,
    live::{AnalysisSession, LiveError, merge::merge_plan_for},
    report::ReportCluster,
    wire_generated::{MergePlan, MergeVerdict},
};

use crate::common::{REFACTOR_MIN_NODES as MIN_NODES, copy_fixture as fixture_workspace};

/// Builds a live session over a fixture.
fn live_session(name: &str) -> Result<(tempfile::TempDir, AnalysisSession)> {
    let workspace = fixture_workspace(name)?;
    let provider = Arc::new(NoopProvider);
    let session = AnalysisSession::new(
        workspace.path().to_path_buf(),
        MIN_NODES,
        false,
        None,
        provider,
    )
    .map_err(|error| anyhow!("session: {error}"))?;
    Ok((workspace, session))
}

/// Resolves a plan for `cluster` through the live public surface.
fn plan_for_cluster(session: &AnalysisSession, cluster: &ReportCluster) -> Result<MergePlan> {
    merge_plan_for(session, &cluster.id).map_err(|error| anyhow!("merge_plan_for: {error}"))
}

/// Resolves the first reported cluster through the live public surface.
fn first_plan(session: &AnalysisSession) -> Result<MergePlan> {
    let report = session.report();
    let cluster = report.clusters.first().context("cluster present")?;
    plan_for_cluster(session, cluster)
}

/// Requires a mechanical plan with its wire edit.
fn assert_mechanical(plan: &MergePlan, subject: &str) -> Result<()> {
    ensure!(
        matches!(plan.verdict, MergeVerdict::Mechanical),
        "{subject}, got {:?}",
        plan.verdict
    );
    ensure!(
        plan.workspace_edit.is_some(),
        "mechanical plans carry the wire WorkspaceEdit"
    );
    Ok(())
}

/// Consumes a reasoned refusal, rejecting a mechanical or partial answer.
fn refusal_reason<'a>(plan: &'a MergePlan, subject: &str) -> Result<&'a str> {
    let MergeVerdict::AiOrHuman { reason } = &plan.verdict else {
        return Err(anyhow!("{subject}"));
    };
    Ok(reason)
}

/// The leaf-gap fixture merges mechanically through the live glue.
#[test]
fn live_session_returns_mechanical_plan() -> Result<()> {
    let (_workspace, session) = live_session("csharp-merge-leafgap")?;
    let plan = first_plan(&session)?;
    assert_mechanical(&plan, "the leaf-gap cluster merges mechanically")
}

/// Unknown ids surface `LiveError::UnknownCluster`.
#[test]
fn live_session_rejects_unknown_ids() -> Result<()> {
    let (_workspace, session) = live_session("csharp-merge-leafgap")?;
    let outcome = merge_plan_for(&session, "ffffffffffffffff");
    ensure!(
        matches!(outcome, Err(LiveError::UnknownCluster { .. })),
        "unknown ids must error with UnknownCluster"
    );
    Ok(())
}

/// Structural drift refuses with a reason through the live glue.
#[test]
fn live_session_refuses_drifted_cluster() -> Result<()> {
    let (_workspace, session) = live_session("csharp-merge-drift")?;
    let plan = first_plan(&session)?;
    let reason = refusal_reason(&plan, "drifted cluster must refuse")?;
    ensure!(!reason.is_empty(), "refusal carries a reason");
    Ok(())
}

/// During the cache-seed window (no installed pipeline) the merge glue
/// answers with a reasoned refusal instead of blocking or erroring.
#[test]
fn cache_seed_window_refuses_with_reason() -> Result<()> {
    let workspace = fixture_workspace("csharp-merge-leafgap")?;
    let provider: Arc<dyn deslop_core::EmbeddingProvider> = Arc::new(NoopProvider);
    // A first full session persists the seed cache the seeded session
    // boots from.
    let warm = AnalysisSession::new(
        workspace.path().to_path_buf(),
        MIN_NODES,
        false,
        None,
        std::sync::Arc::<dyn deslop_core::EmbeddingProvider>::clone(&provider),
    )
    .map_err(|error| anyhow!("warm session: {error}"))?;
    warm.persist_seed_cache();
    let report = warm.report();
    let cluster = report.clusters.first().context("cluster present")?;
    drop(warm);

    let seeded = AnalysisSession::try_seeded_from_cache(
        workspace.path().to_path_buf(),
        MIN_NODES,
        false,
        None,
        provider,
        deslop_core::EmbeddingMode::Off,
    )
    .context("seed cache must hydrate a session")?;
    ensure!(seeded.is_seed_only(), "seeded session has no pipeline yet");
    let plan = plan_for_cluster(&seeded, cluster)?;
    let reason = refusal_reason(&plan, "cache-seed window must refuse")?;
    ensure!(
        reason.contains("warming up"),
        "the refusal names the cache-seed window, got {reason}"
    );
    Ok(())
}

/// [AUTOFIX-CONSOLIDATE-SURFACE]: a cross-file identical definition
/// routes through the live glue to the consolidation engine and answers
/// a mechanical plan carrying the multi-file `WorkspaceEdit`. The
/// reported cluster is the byte-identical `normalise_labels` definition
/// — the whole-file near-miss around it is a container echo the rescue
/// refuses ([FUSED-SHARED-SUBTREE-ECHO]) — so the plan is mechanical,
/// never a refusal that would leave a proven copy unconsolidated.
#[test]
fn live_session_consolidates_cross_file_cluster() -> Result<()> {
    let (_workspace, session) = live_session("rust-consolidate")?;
    let report = session.report();
    let cluster = crate::common::clusters::cross_file_identical_cluster(&report)?;
    ensure!(
        cluster.occurrences.len() == 2,
        "the identical definition is reported once per module"
    );
    let plan = plan_for_cluster(&session, &cluster)?;
    assert_mechanical(
        &plan,
        "the identical `normalise_labels` definition consolidates mechanically",
    )
}

/// [AUTOFIX-CONSOLIDATE-GATE] binding drift through the live glue
/// (issue #279): byte-identical `run` bodies calling a per-module
/// `shift` refuse with the drifting symbol named — never a mechanical
/// plan that would change behaviour.
#[test]
fn live_session_refuses_binding_drifted_consolidation() -> Result<()> {
    let (_workspace, session) = live_session("rust-consolidate-drift")?;
    let report = session.report();
    let cluster = crate::common::clusters::cross_file_identical_cluster(&report)?;
    let plan = plan_for_cluster(&session, &cluster)?;
    let reason = refusal_reason(&plan, "drifted consolidation must refuse")?;
    ensure!(
        reason.contains("shift"),
        "the drifting symbol is named in the refusal, got {reason}"
    );
    ensure!(
        plan.workspace_edit.is_none(),
        "refusals never carry an edit"
    );
    Ok(())
}

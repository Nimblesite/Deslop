//! Regression coverage for GH#45 pipeline observability.

use std::fs;

use anyhow::{Context, Result};
use deslop_core::EmbeddingMode;
use deslop_test_support::pipeline::run_pipeline;

use crate::common::*;

/// Small enough for the observability fixture to form clusters.
const MIN_NODES: u32 = 15;

#[test]
fn issue_45_pipeline_emits_stage_observability_events() -> Result<()> {
    let captured = CapturedEvents::default();
    let subscriber = CaptureSubscriber::new(captured.clone());
    tracing::subscriber::with_default(subscriber, run_observed_pipeline)?;

    assert!(
        captured.len() >= 3,
        "GH#45: expected at least three pipeline observability events: {captured:?}",
    );

    assert_event(
        &captured,
        "pair survival outcome",
        "deslop_core::pair",
        &[
            "survived",
            "dropped_below_fused",
            "dropped_lsh_only_jaccard",
            "dropped_lsh_only_node_count",
        ],
    )?;
    assert_event(
        &captured,
        "ranked clusters built",
        "deslop_core::cluster",
        &["total", "dropped_below_min_members", "largest_mass"],
    )?;
    // The bucket distribution event is retired with the bucket surface:
    // the mass-only report emits its own visibility telemetry instead.
    assert_event(
        &captured,
        "mass-ranked report built",
        "deslop_core::report",
        &["visible_clusters", "clusters_hidden", "highest_mass"],
    )
}

/// Requires the event `message` to come from `target` carrying `fields`.
fn assert_event(
    captured: &CapturedEvents,
    message: &str,
    target: &str,
    fields: &[&str],
) -> Result<()> {
    let event = captured.event(message)?;
    assert_eq!(event.target, target);
    assert_has_fields(&event, fields);
    Ok(())
}

fn run_observed_pipeline() -> Result<()> {
    let root = tempfile::tempdir().context("tempdir")?;
    let src = root.path().join("src");
    fs::create_dir_all(&src).context("create fixture src dir")?;
    fs::write(src.join("Alpha.cs"), OBSERVABILITY_ALPHA).context("write Alpha.cs")?;
    fs::write(src.join("Beta.cs"), OBSERVABILITY_BETA).context("write Beta.cs")?;

    let report = run_pipeline(root.path(), MIN_NODES, EmbeddingMode::Off, None)?;
    assert!(
        !report.clusters.is_empty(),
        "fixture must produce clusters so stage logging is meaningful",
    );
    Ok(())
}

fn assert_has_fields(event: &CapturedEvent, required: &[&str]) {
    assert!(
        event.has_fields(required),
        "GH#45: event {:?} missing required fields {required:?}",
        event.message(),
    );
}

const OBSERVABILITY_ALPHA: &str = r"
namespace Observability;

public sealed class AlphaPipelineProbe
{
    public int Compute(int input)
    {
        if (input < 0) { return 0; }
        int total = 0;
        for (int i = 0; i < input; i = i + 1) { total = total + i; }
        return total;
    }
}
";

const OBSERVABILITY_BETA: &str = r"
namespace Observability;

public sealed class BetaPipelineProbe
{
    public int Run(int limit)
    {
        if (limit < 0) { return 0; }
        int acc = 0;
        for (int j = 0; j < limit; j = j + 1) { acc = acc + j; }
        return acc;
    }
}
";

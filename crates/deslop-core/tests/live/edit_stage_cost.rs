//! [PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS] After a live edit, the stages that measure each candidate pair (the shared-subtree rescue and the content gate) measure only the pairs the edit could have changed, and the ranked build folds only the clusters it could have changed ([PIPELINE-INCREMENTAL-ANALYSIS-CLUSTERS]).
//!
//! Wall time depends on the machine, so this suite pins the work: the `input` each stage records for one pass. An edit to one unrelated file may re-measure no more pairs than that file holds on its own; the untouched clone pair keeps its verdicts and stays reported. Black-box: it drives [`AnalysisSession`] the way a watcher event does and reads the pipeline's own `tracing` records.

#![cfg(feature = "live")]

use std::fs;

use anyhow::{Context, Result};

use crate::common::{
    copy_fixture,
    live_edits::{
        assert_clustered_files, copies_workspace, inventory_source, lone_file_cost, observed_with,
        save_round, stage_input, COPY_FILES, EDITED_FILE, EDIT_ROUNDS,
    },
    live_session, CapturedEvents,
};

const FIXTURE: &str = "csharp-small";
const CLONE_FILES: [&str; 2] = ["Alpha.cs", "Beta.cs"];
/// The measuring stages, in pipeline order: two per pair, one per cluster.
const MEASURING_STAGES: [&str; 3] = ["shared_subtree_rescue", "pair_content_gate", "ranked_build"];

/// The `input` each measuring stage recorded in the last pass, in stage order.
fn measured_inputs(captured: &CapturedEvents) -> Result<[u64; 3]> {
    let [rescue, gate, ranked] = MEASURING_STAGES;
    Ok([
        stage_input(captured, rescue)?,
        stage_input(captured, gate)?,
        stage_input(captured, ranked)?,
    ])
}

#[test]
fn an_edit_to_one_file_measures_only_that_files_pairs() -> Result<()> {
    let workspace = copy_fixture(FIXTURE)?;
    let root = workspace.path();
    fs::write(root.join(EDITED_FILE), inventory_source(0)).context("write inventory")?;

    // Interaction 1: the cold pass measures the clone pair, so the stages are not blind.
    let (mut session, cold) = observed_with(|| live_session(root), measured_inputs)?;
    assert_clustered_files(&session.report(), &CLONE_FILES, "cold");
    for (stage, input) in MEASURING_STAGES.iter().zip(cold) {
        assert!(
            input > 0,
            "cold {stage} must measure the clone pair, or this test is blind"
        );
    }

    // Interactions 2..: each save measures no more pairs than the edited file holds alone.
    for round in 1..=EDIT_ROUNDS {
        let before = session.generation();
        let ((), edit) = observed_with(
            || save_round(&mut session, root, EDITED_FILE, inventory_source, round),
            measured_inputs,
        )?;
        let alone = lone_file_cost(EDITED_FILE, &inventory_source(round), measured_inputs)?;
        assert!(
            session.generation() > before,
            "round {round}: a real edit publishes a generation"
        );
        assert_clustered_files(&session.report(), &CLONE_FILES, "after edit");
        for (((stage, edited), lone), whole) in
            MEASURING_STAGES.iter().zip(edit).zip(alone).zip(cold)
        {
            assert!(
                edited <= lone,
                "round {round}: {stage} measured {edited} items for an edit to a file that holds {lone} alone; the cold workspace measured {whole}",
            );
        }
    }
    Ok(())
}

/// The copy-recovery stage, whose `input` is the shape families it walked.
const RECOVERY_STAGE: &str = "shape_families_and_copy_recovery";

#[test]
fn an_edit_to_one_file_walks_only_the_copy_families_it_touches() -> Result<()> {
    let read = |captured: &CapturedEvents| stage_input(captured, RECOVERY_STAGE);
    let workspace = copies_workspace()?;
    let root = workspace.path();
    let (mut session, cold) = observed_with(|| live_session(root), read)?;
    assert!(
        cold > 0,
        "cold recovery must walk the three-copy family, or this test is blind"
    );
    for round in 1..=EDIT_ROUNDS {
        let ((), edited) = observed_with(
            || save_round(&mut session, root, EDITED_FILE, inventory_source, round),
            read,
        )?;
        let lone = lone_file_cost(EDITED_FILE, &inventory_source(round), read)?;
        assert!(
            edited <= lone,
            "round {round}: recovery walked {edited} families for an edit to a file that holds {lone} alone; the cold workspace walked {cold}"
        );
        assert_clustered_files(&session.report(), &COPY_FILES, &format!("round {round}"));
    }
    Ok(())
}

//! [PIPELINE-INCREMENTAL-ANALYSIS-TREES] A live edit parses trees only for the files whose pairs or clusters it re-measures; the trees of untouched files stay unparsed.
//!
//! Black-box: it drives [`AnalysisSession`] the way a watcher event does and reads the `trees_parsed` / `trees_available` fields of the pipeline's own `render complete` record.

#![cfg(feature = "live")]

use anyhow::{anyhow, Context, Result};

use crate::common::{
    live_edits::{
        assert_clustered_files, copies_workspace, inventory_source, lone_file_cost, observed_with,
        parse_u64_field, save_round, COPY_FILES, EDITED_FILE, EDIT_ROUNDS,
    },
    live_session, CapturedEvents,
};

const RENDER_MESSAGE: &str = "render complete";

/// `(trees_parsed, trees_available)` from the last pass's render record.
fn tree_counts(captured: &CapturedEvents) -> Result<(u64, u64)> {
    let events = captured.events(RENDER_MESSAGE)?;
    let event = events
        .last()
        .ok_or_else(|| anyhow!("no {RENDER_MESSAGE} record"))?;
    Ok((
        parse_u64_field(&event.values, "trees_parsed")?,
        parse_u64_field(&event.values, "trees_available")?,
    ))
}

#[test]
fn an_edit_to_one_file_parses_only_the_trees_it_re_measures() -> Result<()> {
    let workspace = copies_workspace()?;
    let root = workspace.path();
    let workspace_files = u64::try_from(COPY_FILES.len() + 1).context("file count")?;

    // Interaction 1: the cold pass measures the copies, so it reads their trees.
    let (mut session, (cold_parsed, cold_available)) =
        observed_with(|| live_session(root), tree_counts)?;
    assert_eq!(
        cold_available, workspace_files,
        "every workspace file can yield a tree"
    );
    assert!(
        cold_parsed >= u64::try_from(COPY_FILES.len()).context("copy count")?,
        "cold pass parsed {cold_parsed} trees; measuring {} copies needs each one",
        COPY_FILES.len()
    );
    assert_clustered_files(&session.report(), &COPY_FILES, "cold");

    // Interactions 2..: each save parses no more trees than the edited file costs alone.
    for round in 1..=EDIT_ROUNDS {
        let before = session.generation();
        let ((), (edit_parsed, edit_available)) = observed_with(
            || save_round(&mut session, root, EDITED_FILE, inventory_source, round),
            tree_counts,
        )?;
        let (lone_parsed, lone_available) =
            lone_file_cost(EDITED_FILE, &inventory_source(round), tree_counts)?;
        assert!(
            session.generation() > before,
            "round {round}: a real edit publishes a generation"
        );
        assert_eq!(
            edit_available, workspace_files,
            "round {round}: no file lost"
        );
        assert_eq!(
            lone_available, 1,
            "round {round}: the lone workspace holds one file"
        );
        assert!(
            edit_parsed <= lone_parsed,
            "round {round}: the edit parsed {edit_parsed} trees; the edited file alone costs {lone_parsed}, the cold workspace {cold_parsed}"
        );
        assert!(
            edit_parsed < cold_parsed,
            "round {round}: the edit parsed {edit_parsed} trees, as many as the cold pass's {cold_parsed}"
        );
        assert_clustered_files(&session.report(), &COPY_FILES, &format!("round {round}"));
    }
    Ok(())
}

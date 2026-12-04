//! [LIVE-SCHEDULER-MEMORY-CEILING] A live session whose process footprint passes the configured ceiling says so and stops keeping the per-edit reuse state; its reports stay exactly what an unconstrained session publishes.
//!
//! Black-box: it drives [`AnalysisSession`] the way a watcher event does, sets the ceiling through `.deslop.toml`, and reads the pipeline's own `tracing` records. The footprint is the test process's real one, so the constrained workspace uses the smallest ceiling a config may name, which any process exceeds.

#![cfg(feature = "live")]

use std::{fs, path::Path};

use anyhow::{anyhow, Context, Result};

use crate::common::{
    live_edits::{
        assert_clustered_files, comparable, copies_workspace, inventory_source, observed,
        save_round, COPY_FILES, EDITED_FILE, EDIT_ROUNDS,
    },
    live_session, CapturedEvents,
};

const CONFIG_FILE: &str = ".deslop.toml";
/// The smallest ceiling a config may name: every process holds more.
const SMALLEST_CEILING_MIB: u64 = 1;
const CEILING_MESSAGE: &str = "live memory ceiling reached";
const STAGE_MESSAGE: &str = "cluster stage complete";
const PAIRING_STAGE: &str = "candidate_pairs";
const CEILING_KEY: &str = "tuning.live.memory_ceiling_mib";

/// Writes a config naming `ceiling` MiB as the live memory ceiling.
fn write_ceiling(root: &Path, ceiling: u64) -> Result<()> {
    let config = format!("[tuning.live]\nmemory_ceiling_mib = {ceiling}\n");
    fs::write(root.join(CONFIG_FILE), config).context("write config")
}

/// Records the last pass fed to pairing.
fn paired_records(captured: &CapturedEvents) -> Result<u64> {
    captured
        .events(STAGE_MESSAGE)?
        .iter()
        .rfind(|event| event.values.get("stage").map(String::as_str) == Some(PAIRING_STAGE))
        .and_then(|event| event.values.get("input"))
        .ok_or_else(|| anyhow!("no {PAIRING_STAGE} record"))?
        .parse()
        .context("pairing input is not a count")
}

/// `(footprint_mib, ceiling_mib)` of every ceiling record the pass logged.
fn ceiling_records(captured: &CapturedEvents) -> Result<Vec<(u64, u64)>> {
    captured
        .all()
        .iter()
        .filter(|event| event.message() == Some(CEILING_MESSAGE))
        .map(|event| {
            let field = |name: &str| -> Result<u64> {
                event
                    .values
                    .get(name)
                    .ok_or_else(|| anyhow!("{CEILING_MESSAGE} lacks {name}"))?
                    .parse()
                    .with_context(|| format!("{name} is not a count"))
            };
            Ok((field("footprint_mib")?, field("ceiling_mib")?))
        })
        .collect()
}

/// Asserts the pass logged exactly one ceiling record, with the footprint above the ceiling.
fn assert_over_ceiling(captured: &CapturedEvents, when: &str) -> Result<()> {
    let records = ceiling_records(captured)?;
    let [(footprint, ceiling)] = records.as_slice() else {
        return Err(anyhow!(
            "{when}: expected one ceiling record, saw {records:?}"
        ));
    };
    assert_eq!(
        *ceiling, SMALLEST_CEILING_MIB,
        "{when}: the configured ceiling is logged"
    );
    assert!(
        footprint > ceiling,
        "{when}: logged footprint {footprint} MiB must exceed the ceiling {ceiling} MiB"
    );
    Ok(())
}

#[test]
fn a_session_over_its_memory_ceiling_logs_it_and_sheds_edit_reuse() -> Result<()> {
    let free = copies_workspace()?;
    let capped = copies_workspace()?;
    write_ceiling(capped.path(), SMALLEST_CEILING_MIB)?;

    // Interaction 1: cold passes. Only the capped session reports its ceiling.
    let (mut free_session, free_cold) = observed(|| live_session(free.path()))?;
    let (mut capped_session, capped_cold) = observed(|| live_session(capped.path()))?;
    assert_eq!(
        ceiling_records(&free_cold)?,
        Vec::new(),
        "default ceiling is not reached"
    );
    assert_over_ceiling(&capped_cold, "cold")?;
    let cold_paired = paired_records(&capped_cold)?;
    assert_eq!(
        cold_paired,
        paired_records(&free_cold)?,
        "both cold passes pair every record"
    );
    assert!(
        cold_paired > 0,
        "the cold pass pairs the copies, or this test is blind"
    );
    assert_eq!(
        comparable(&capped_session.report())?,
        comparable(&free_session.report())?,
        "cold: the ceiling never changes a report"
    );
    assert_clustered_files(&capped_session.report(), &COPY_FILES, "cold capped");

    // Interactions 2..: the free session re-pairs the edit alone; the capped one pairs everything again, and both publish the same report.
    for round in 1..=EDIT_ROUNDS {
        let before = capped_session.generation();
        let save = |session: &mut _, root: &Path| {
            observed(|| save_round(session, root, EDITED_FILE, inventory_source, round))
        };
        let ((), free_edit) = save(&mut free_session, free.path())?;
        let ((), capped_edit) = save(&mut capped_session, capped.path())?;
        let (_, fresh) = observed(|| live_session(free.path()))?;
        assert!(
            capped_session.generation() > before,
            "round {round}: the edit publishes"
        );
        assert_eq!(
            ceiling_records(&free_edit)?,
            Vec::new(),
            "round {round}: free stays quiet"
        );
        assert_over_ceiling(&capped_edit, &format!("round {round}"))?;
        let (free_paired, capped_paired) =
            (paired_records(&free_edit)?, paired_records(&capped_edit)?);
        assert_eq!(
            capped_paired,
            paired_records(&fresh)?,
            "round {round}: over the ceiling an edit pairs what a cold pass pairs"
        );
        assert!(
            free_paired < capped_paired,
            "round {round}: under the ceiling the edit re-pairs {free_paired} records, fewer than all {capped_paired}"
        );
        assert_eq!(
            comparable(&capped_session.report())?,
            comparable(&free_session.report())?,
            "round {round}: the ceiling never changes a report"
        );
        assert_clustered_files(
            &capped_session.report(),
            &COPY_FILES,
            &format!("round {round}"),
        );
    }
    Ok(())
}

#[test]
fn a_zero_memory_ceiling_is_refused_by_name() -> Result<()> {
    let workspace = copies_workspace()?;
    write_ceiling(workspace.path(), 0)?;
    let Err(error) = live_session(workspace.path()) else {
        return Err(anyhow!("a zero ceiling must be refused"));
    };
    let message = format!("{error:#}");
    assert!(
        message.contains(CEILING_KEY),
        "the refusal names the key: {message}"
    );
    assert!(
        message.contains(CONFIG_FILE),
        "the refusal names the file: {message}"
    );
    Ok(())
}

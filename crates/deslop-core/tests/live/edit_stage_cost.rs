//! [PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS] After a live edit, the stages that measure each candidate pair (the shared-subtree rescue and the content gate) measure only the pairs the edit could have changed, and the ranked build folds only the clusters it could have changed ([PIPELINE-INCREMENTAL-ANALYSIS-CLUSTERS]).
//!
//! Wall time depends on the machine, so this suite pins the work: the `input` each stage records for one pass. An edit to one unrelated file may re-measure no more pairs than that file holds on its own; the untouched clone pair keeps its verdicts and stays reported. Black-box: it drives [`AnalysisSession`] the way a watcher event does and reads the pipeline's own `tracing` records.

#![cfg(feature = "live")]

use std::fs;

use anyhow::{Context, Result};

use crate::common::{
    copy_fixture,
    live_edits::{
        assert_clustered_files, comparable, copies_workspace, inventory_source, lone_file_cost,
        observed_with, parse_u64_field, save_edit, save_round, stage_input, COPY_FILES,
        EDITED_FILE, EDIT_ROUNDS,
    },
    live_session, live_session_at, CapturedEvents,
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

/// Shared boilerplate method placed in the star-centre file, every untouched
/// sibling file, and the edited file so every save makes its bucket dirty.
const SHARED_BUCKET_METHOD: &str = "\
        public int SharedBoilerplate(int[] values, int floor)\n\
        {\n\
            var acc = 0;\n\
            foreach (var v in values)\n\
            {\n\
                if (v > floor) { acc = acc + v * 3; }\n\
                else { acc = acc + floor; }\n\
            }\n\
            return acc - floor;\n\
        }\n";

/// Independent duplicated method shared only by the untouched sibling files,
/// structurally distinct from `SHARED_BUCKET_METHOD` so `Z_Edited` never pairs
/// with it directly.
fn untouched_sibling_source(stem: &str, drift: usize) -> String {
    let extra = if drift == 0 {
        String::new()
    } else {
        format!("            map[\"drift\"] = {drift};\n")
    };
    format!(
        "using System.Collections.Generic;\n\nnamespace Sib{stem}\n{{\n    public class {stem}\n    {{\n{SHARED_BUCKET_METHOD}\n\
         \x20       public string IndependentLogic(string tag, string fallback)\n\
         \x20       {{\n\
         \x20           var map = new Dictionary<string, int>();\n\
         \x20           map[\"alpha\"] = tag.Length;\n\
         \x20           map[\"beta\"] = fallback.Length;\n\
         \x20           map[\"gamma\"] = tag.Length + fallback.Length;\n\
         {extra}\
         \x20           return tag + \":\" + fallback + \":\" + map.Count;\n\
         \x20       }}\n    }}\n}}\n"
    )
}

/// Edited file sorting last so `A_StarCenter.cs` remains the bucket's star centre.
fn shared_bucket_edited_source(round: u8) -> String {
    let extra = "            score = score + 1;\n".repeat(usize::from(round));
    format!(
        "namespace EditedTail\n{{\n    public class ZEdited\n    {{\n{SHARED_BUCKET_METHOD}\n\
         \x20       public int LocalEdit(int seed)\n\
         \x20       {{\n\
         \x20           var score = seed * 7;\n\
         {extra}\
         \x20           return score;\n\
         \x20       }}\n    }}\n}}\n"
    )
}

/// #616: editing a file that shares a structural/LSH bucket with many untouched
/// siblings (where an untouched file stays the star centre) must not unsettle
/// those siblings' independent rescue pairs, copy-recovery families, or folds,
/// while staying report-equivalent to a cold scan.
#[test]
fn editing_a_file_in_a_shared_bucket_does_not_unsettle_untouched_siblings() -> Result<()> {
    const SIBLINGS: [&str; 6] = [
        "B_Sibling.cs",
        "C_Sibling.cs",
        "D_Sibling.cs",
        "E_Sibling.cs",
        "F_Sibling.cs",
        "G_Sibling.cs",
    ];
    const STAR_CENTER: &str = "A_StarCenter.cs";
    const TAIL_FILE: &str = "Z_Edited.cs";
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    fs::write(
        root.join(STAR_CENTER),
        format!("namespace Root\n{{\n    public class AStarCenter\n    {{\n{SHARED_BUCKET_METHOD}    }}\n}}\n"),
    )?;
    for (idx, name) in SIBLINGS.iter().enumerate() {
        let stem = name.trim_end_matches(".cs");
        let drift = usize::from(idx >= 3);
        fs::write(root.join(name), untouched_sibling_source(stem, drift))?;
    }
    fs::write(root.join(TAIL_FILE), shared_bucket_edited_source(0))?;

    let read_all = |captured: &CapturedEvents| -> Result<[u64; 4]> {
        let [rescue, gate, ranked] = MEASURING_STAGES;
        Ok([
            stage_input(captured, rescue)?,
            stage_input(captured, gate)?,
            stage_input(captured, RECOVERY_STAGE)?,
            stage_input(captured, ranked)?,
        ])
    };
    let (mut session, cold) = observed_with(|| live_session(root), read_all)?;
    let has_independent = session.report().clusters.iter().any(|cluster| {
        cluster.occurrences.len() == SIBLINGS.len()
            && SIBLINGS.iter().all(|name| {
                cluster
                    .occurrences
                    .iter()
                    .any(|occ| occ.path.ends_with(name))
            })
    });
    assert!(
        has_independent,
        "cold scan must find the 6-file independent cluster"
    );

    // Baseline workspace: the exact same 8 files WITHOUT the untouched siblings'
    // IndependentLogic method. Editing Z_Edited.cs must do zero extra work for
    // IndependentLogic even though B..G share a dirty bucket with Z_Edited.cs.
    let base_ws = tempfile::tempdir().context("base tempdir")?;
    let base_root = base_ws.path();
    fs::write(
        base_root.join(STAR_CENTER),
        format!("namespace Root\n{{\n    public class AStarCenter\n    {{\n{SHARED_BUCKET_METHOD}    }}\n}}\n"),
    )?;
    for name in SIBLINGS {
        let stem = name.trim_end_matches(".cs");
        fs::write(
            base_root.join(name),
            format!("namespace Sib{stem}\n{{\n    public class {stem}\n    {{\n{SHARED_BUCKET_METHOD}    }}\n}}\n"),
        )?;
    }
    fs::write(base_root.join(TAIL_FILE), shared_bucket_edited_source(0))?;
    let mut base_session = live_session(base_root)?;

    for round in 1..=EDIT_ROUNDS {
        let body = shared_bucket_edited_source(round);
        let ((), edit) = observed_with(
            || save_edit(&mut session, root, TAIL_FILE, &body, round),
            read_all,
        )?;
        let ((), base_edit) = observed_with(
            || save_edit(&mut base_session, base_root, TAIL_FILE, &body, round),
            read_all,
        )?;
        let cold_after = live_session(root)?;
        assert_eq!(
            comparable(&session.report())?,
            comparable(&cold_after.report())?,
            "round {round}: live report must equal cold scan"
        );
        // Untouched siblings' IndependentLogic pairs/families/folds must not re-run.
        let stage_names = [
            "shared_subtree_rescue",
            "pair_content_gate",
            RECOVERY_STAGE,
            "ranked_build",
        ];
        for ((name, full_cost), (base_cost, cold_cost)) in stage_names
            .iter()
            .zip(edit)
            .zip(base_edit.into_iter().zip(cold))
        {
            assert!(
                full_cost <= base_cost,
                "round {round}: {name} measured {full_cost} items with IndependentLogic in 6 shared-bucket siblings vs {base_cost} without (cold={cold_cost})"
            );
        }
    }

    assert_shared_bucket_transitions_match_cold(&mut session, root, STAR_CENTER)
}

/// Differential equivalence across join, leave, star-centre replacement,
/// rename, and delete on the shared-bucket workspace (#616).
fn assert_shared_bucket_transitions_match_cold(
    session: &mut deslop_core::live::AnalysisSession,
    root: &std::path::Path,
    star_center: &str,
) -> Result<()> {
    let check = |live: &deslop_core::live::AnalysisSession, step: &str| -> Result<()> {
        let cold_now = live_session(root)?;
        assert_eq!(
            comparable(&live.report())?,
            comparable(&cold_now.report())?,
            "{step}: incremental report must equal cold scan"
        );
        Ok(())
    };
    save_edit(
        session,
        root,
        star_center,
        "namespace Root { public class AStarCenter { public int Alone() => 1; } }\n",
        10,
    )?;
    check(session, "star-centre leaves bucket")?;
    let joined = root.join("AA_NewLeader.cs");
    fs::write(
        &joined,
        format!("namespace Lead\n{{\n    public class AANewLeader\n    {{\n{SHARED_BUCKET_METHOD}    }}\n}}\n"),
    )?;
    session
        .apply_changes(std::slice::from_ref(&joined))
        .map(drop)?;
    check(session, "new leading file joins bucket")?;
    let old_sib = root.join("B_Sibling.cs");
    let renamed_sib = root.join("H_Renamed.cs");
    fs::rename(&old_sib, &renamed_sib)?;
    session.apply_changes(&[old_sib, renamed_sib]).map(drop)?;
    check(session, "sibling renamed")?;
    fs::remove_file(&joined)?;
    session.apply_changes(&[joined]).map(drop)?;
    check(session, "leading file deleted")?;
    // 5. Unrelated star centre stays in front while edited file gains then
    // loses a copy recovered behind it ([PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY]:
    // recovered pairs touching a changed file still keep incremental == cold).
    let star_unrelated = "\
namespace Root
{
    public class AStarCenter
    {
        public int SharedBoilerplate(int[] prices, int minimum)
        {
            var sum = 0;
            foreach (var p in prices)
            {
                if (p > minimum) { sum = sum + p * 9; }
                else { sum = sum + minimum; }
            }
            return sum - minimum;
        }
    }
}
";
    save_edit(session, root, star_center, star_unrelated, 11)?;
    check(session, "unrelated star centre separates copies")?;
    save_edit(
        session,
        root,
        "Z_Edited.cs",
        "namespace EditedTail { public class ZEdited { public int Gone() => 42; } }\n",
        12,
    )?;
    check(
        session,
        "edited file drops recovered copy behind unrelated star",
    )?;
    save_edit(
        session,
        root,
        "Z_Edited.cs",
        &shared_bucket_edited_source(1),
        13,
    )?;
    check(
        session,
        "edited file regains recovered copy behind unrelated star",
    )?;
    Ok(())
}

/// Stage name for the verbatim-subgroup noise split.
const NOISE_SPLIT_STAGE: &str = "noise_verbatim_split";
/// Tracing message emitted by `ParseCache::log_noise_totals`.
const NOISE_TOTALS_MESSAGE: &str = "cluster noise filter totals";
/// Run-cumulative stage label emitted once `report_build` finishes noise checks.
const NOISE_CUMULATIVE_STAGE: &str = "run_cumulative_after_report_render";
/// Floor used by the contract-boundary fixture so both pairs cluster.
const CONTRACT_MIN_NODES: u32 = 12;

/// Total `noise_verbatim_split` evaluated clusters and cumulative noise-filter calls.
fn noise_work(captured: &CapturedEvents) -> Result<[u64; 2]> {
    let split_input = stage_input(captured, NOISE_SPLIT_STAGE)?;
    let filter_calls = captured
        .events(NOISE_TOTALS_MESSAGE)?
        .into_iter()
        .filter(|event| {
            event.values.get("stage").map(String::as_str) == Some(NOISE_CUMULATIVE_STAGE)
        })
        .try_fold(0_u64, |acc, event| {
            Ok::<u64, anyhow::Error>(acc.saturating_add(parse_u64_field(&event.values, "calls")?))
        })?;
    Ok([split_input, filter_calls])
}

/// Unrelated Python module edited inside a function body without altering declarations.
fn unrelated_python_source(round: u8) -> String {
    let extra = "    total += step\n".repeat(usize::from(round));
    format!(
        "class ScratchHelper:\n    def tally(self, step):\n        total = step * 3\n{extra}        return total\n"
    )
}

/// Returns the `hidden` flags for every cluster occurrence ending with `file`.
fn file_hidden_flags(report: &deslop_core::report::Report, file: &str) -> Vec<bool> {
    report
        .clusters
        .iter()
        .flat_map(|cluster| &cluster.occurrences)
        .filter(|occ| occ.path.ends_with(file))
        .map(|occ| occ.hidden)
        .collect()
}

/// #616: editing an unrelated file's function body must reuse untouched clusters'
/// `noise_verbatim_split` and `report_build` noise verdicts, while editing or
/// deleting a base-class contract file must invalidate that language's carried
/// polymorphic verdicts and match a cold scan bit-for-bit.
#[test]
fn editing_reuses_untouched_noise_verdicts_and_invalidates_on_contract_change() -> Result<()> {
    const CONTRACT_FIXTURE: &str = "python-inherited-contract-boundary";
    const SINK_PAIR: [&str; 2] = ["s3_sink.py", "gcs_sink.py"];
    const WORKER_PAIR: [&str; 2] = ["invoice_worker.py", "user_worker.py"];
    const SCRATCH_FILE: &str = "scratch_helper.py";
    const BASE_FILE: &str = "ledger_base.py";
    const GENERATED_BANNER: &str = "# Code generated by test. DO NOT EDIT.\n";
    let workspace = copy_fixture(CONTRACT_FIXTURE)?;
    let root = workspace.path();
    fs::write(root.join(SCRATCH_FILE), unrelated_python_source(0))?;
    let original_base = fs::read_to_string(root.join(BASE_FILE))?;
    let original_worker = fs::read_to_string(root.join(WORKER_PAIR[0]))?;
    let check_cold = |live: &deslop_core::live::AnalysisSession, step: &str| -> Result<()> {
        let cold_now = live_session_at(root, CONTRACT_MIN_NODES)?;
        assert_eq!(
            comparable(&live.report())?,
            comparable(&cold_now.report())?,
            "{step}: live report must match cold scan"
        );
        Ok(())
    };

    let has_pair = |report: &deslop_core::report::Report, files: [&str; 2]| {
        report.clusters.iter().any(|c| {
            files
                .iter()
                .all(|f| c.occurrences.iter().any(|o| o.path.ends_with(f)))
        })
    };

    // 1. Cold scan: LedgerSink.record_entry suppresses the sink pair; workers surface.
    let (mut session, [cold_splits, cold_calls]) =
        observed_with(|| live_session_at(root, CONTRACT_MIN_NODES), noise_work)?;
    assert!(
        cold_splits > 0 && cold_calls > 0,
        "cold must run noise stages"
    );
    assert!(!has_pair(&session.report(), SINK_PAIR));
    assert!(has_pair(&session.report(), WORKER_PAIR));

    // 2. Body-only edits to an unrelated file reuse untouched noise splits & report verdicts.
    for round in 1..=EDIT_ROUNDS {
        let body = unrelated_python_source(round);
        let ((), [edit_splits, edit_calls]) = observed_with(
            || save_edit(&mut session, root, SCRATCH_FILE, &body, round),
            noise_work,
        )?;
        assert_eq!(edit_splits, 0, "round {round} splits (cold={cold_splits})");
        assert_eq!(edit_calls, 0, "round {round} calls (cold={cold_calls})");
        check_cold(&session, &format!("round {round} body-only edit"))?;
    }

    // 3. Removing, restoring, and deleting ledger_base.py invalidates Python contracts.
    let renamed = original_base.replace("record_entry", "archived_entry");
    save_edit(&mut session, root, BASE_FILE, &renamed, 10)?;
    assert!(has_pair(&session.report(), SINK_PAIR));
    check_cold(&session, "contract method removed")?;
    save_edit(&mut session, root, BASE_FILE, &original_base, 11)?;
    assert!(!has_pair(&session.report(), SINK_PAIR));
    check_cold(&session, "contract method restored")?;
    let base_path = root.join(BASE_FILE);
    fs::remove_file(&base_path)?;
    session.apply_changes(&[base_path]).map(drop)?;
    assert!(has_pair(&session.report(), SINK_PAIR));
    check_cold(&session, "contract file deleted")?;

    // 4. Deleting a file then recreating it with a generated banner flips its banner verdict.
    let worker_path = root.join(WORKER_PAIR[0]);
    fs::remove_file(&worker_path)?;
    session.apply_changes(&[worker_path]).map(drop)?;
    assert!(!has_pair(&session.report(), WORKER_PAIR));
    check_cold(&session, "worker deleted")?;
    let bannered = format!("{GENERATED_BANNER}{original_worker}");
    save_edit(&mut session, root, WORKER_PAIR[0], &bannered, 12)?;
    let flags = file_hidden_flags(&session.report(), WORKER_PAIR[0]);
    assert!(!flags.is_empty() && flags.into_iter().all(|hidden| hidden));
    check_cold(&session, "worker recreated with generated banner")?;
    save_edit(&mut session, root, WORKER_PAIR[0], &original_worker, 13)?;
    assert!(file_hidden_flags(&session.report(), WORKER_PAIR[0])
        .into_iter()
        .any(|hidden| !hidden));
    check_cold(&session, "worker banner removed")
}

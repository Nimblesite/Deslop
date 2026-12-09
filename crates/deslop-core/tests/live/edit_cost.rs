//! [LIVE-PERF-BUDGETS] A live edit costs work in proportion to the file it touched.
//!
//! A production `deslop-lsp` over the Osprey checkout (2,935 files, 1.24 million fingerprints) fed every fingerprint of the workspace back through candidate pairing on each saved edit: 33.6 million LSH pair visits and a 2–3 GB working set per pass, 11–15 s on an idle machine and up to 1,000 s on a busy one, nine passes in six minutes while an agent edited. The incremental budget is 500 ms for ten changed files.
//!
//! Wall time and resident memory depend on the machine, so this suite pins the work that causes them: the counts the pairing stage reports for one pass. Black-box: it drives [`AnalysisSession`] the way a watcher event does and reads the pipeline's own `tracing` records.

#![cfg(feature = "live")]

use std::fs;

use anyhow::{anyhow, Context, Result};
use deslop_core::report::Report;

use crate::common::{
    copy_fixture,
    live_edits::{
        assert_clustered_files, lone_file_cost, observed_with, parse_u64_field, save_round,
        stage_input,
    },
    live_session, CapturedEvents,
};

const FIXTURE: &str = "csharp-small";
/// The file the test edits; it shares no structure with the fixture's clone pair.
const EDITED_FILE: &str = "Ledger.cs";
const CLONE_FILES: [&str; 2] = ["Alpha.cs", "Beta.cs"];
const WORKSPACE_FILE_COUNT: usize = 3;
const PAIRING_STAGE: &str = "candidate_pairs";
const LSH_MESSAGE: &str = "pairs: post-lsh";
/// Successive saves of the edited file, each a structural change.
const EDIT_ROUNDS: u8 = 3;

/// One more statement in the edited method.
const EXTRA_STATEMENT: &str = "            entries.Add(\"extra\");\n";

/// A ledger class unrelated to the fixture; `round` adds statements so every save changes structure.
fn ledger_source(round: u8) -> String {
    let extra = EXTRA_STATEMENT.repeat(usize::from(round));
    format!(
        "using System.Collections.Generic;\n\nnamespace Books\n{{\n    public class Ledger\n    {{\n        private readonly List<string> entries = new List<string>();\n\n        public string Describe(string owner)\n        {{\n{extra}            entries.Add(owner);\n            entries.Sort();\n            return string.Join(\"|\", entries) + \":\" + entries.Count;\n        }}\n    }}\n}}\n"
    )
}

/// What the pairing stage reported for one pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PairingWork {
    /// Fingerprints fed into candidate pairing.
    fingerprints: u64,
    /// LSH pair visits.
    lsh_scanned: u64,
}

/// Reads the last pass's pairing counts out of the captured records.
fn pairing_work(captured: &CapturedEvents) -> Result<PairingWork> {
    let lsh = captured
        .events(LSH_MESSAGE)?
        .pop()
        .ok_or_else(|| anyhow!("no {LSH_MESSAGE} record"))?;
    Ok(PairingWork {
        fingerprints: stage_input(captured, PAIRING_STAGE)?,
        lsh_scanned: parse_u64_field(&lsh.values, "lsh_scanned")?,
    })
}

/// Asserts the report still carries the fixture's clone pair, whole.
fn assert_clone_pair_reported(report: &Report, when: &str) {
    assert_eq!(
        report.files_analysed, WORKSPACE_FILE_COUNT,
        "{when}: files analysed"
    );
    assert_clustered_files(report, &CLONE_FILES, when);
}

#[test]
fn an_edit_to_one_file_pairs_only_that_file() -> Result<()> {
    let workspace = copy_fixture(FIXTURE)?;
    let root = workspace.path();
    fs::write(root.join(EDITED_FILE), ledger_source(0)).context("write ledger")?;

    // Interaction 1: the cold pass pairs the whole workspace, clone pair included.
    let (mut session, cold) = observed_with(|| live_session(root), pairing_work)?;
    assert_clone_pair_reported(&session.report(), "cold");
    assert!(
        cold.lsh_scanned > 0,
        "the clone pair must reach LSH pairing, or this test is blind"
    );

    // Interactions 2..: each save of the unrelated file is a real edit, and costs no more pairing than that file alone.
    for round in 1..=EDIT_ROUNDS {
        let before = session.generation();
        let ((), edit) = observed_with(
            || save_round(&mut session, root, EDITED_FILE, ledger_source, round),
            pairing_work,
        )?;
        let alone = lone_file_cost(EDITED_FILE, &ledger_source(round), pairing_work)?;
        assert!(
            session.generation() > before,
            "round {round}: a real edit publishes a generation"
        );
        assert_clone_pair_reported(&session.report(), "after edit");
        assert!(
            edit.fingerprints <= alone.fingerprints,
            "round {round}: pairing was fed {} fingerprints for an edit to a file that holds {}; the cold workspace pass was fed {}",
            edit.fingerprints,
            alone.fingerprints,
            cold.fingerprints,
        );
        assert!(
            edit.lsh_scanned <= alone.lsh_scanned,
            "round {round}: {} LSH pair visits for an edit whose file alone costs {}; the untouched Alpha/Beta pair was rescanned (cold pass: {})",
            edit.lsh_scanned,
            alone.lsh_scanned,
            cold.lsh_scanned,
        );
    }
    Ok(())
}

/// Small and large unchanged peer counts sharing LSH buckets with `ZEdited.cs`.
const SMALL_SHARED_PEERS: usize = 3;
const LARGE_SHARED_PEERS: usize = 12;
/// File sorted after every `CloneNN.cs` so the shared bucket centre stays unchanged.
const SHARED_EDITED_FILE: &str = "ZEdited.cs";

/// Shared class body repeated across unchanged peers and `ZEdited.cs`.
fn shared_peer_source(tag: &str, extra_lines: usize) -> String {
    let extra = EXTRA_STATEMENT.repeat(extra_lines);
    format!(
        "using System.Collections.Generic;\n\nnamespace Shared\n{{\n    public class Worker_{tag}\n    {{\n        private readonly List<string> entries = new List<string>();\n\n        public string FormatReport(string owner, string region, int quarter)\n        {{\n            entries.Add(owner);\n            entries.Add(region);\n            entries.Add(quarter.ToString());\n            entries.Sort();\n            var header = owner + \":\" + region + \":\" + quarter;\n            var joined = string.Join(\"|\", entries);\n            return header + \"=\" + joined + \"#\" + entries.Count;\n        }}\n\n        public string Touch(string owner)\n        {{\n{extra}            entries.Add(owner);\n            return owner + \":\" + entries.Count;\n        }}\n    }}\n}}\n"
    )
}

/// Measures one edit to `ZEdited.cs` alongside `peer_count` unchanged peer files.
fn shared_bucket_edit_work(peer_count: usize) -> Result<PairingWork> {
    let dir = tempfile::tempdir().context("create shared-bucket temp workspace")?;
    let root = dir.path();
    for idx in 0..peer_count {
        let name = format!("Clone{idx:02}.cs");
        fs::write(
            root.join(name),
            shared_peer_source(&format!("P{idx:02}"), 0),
        )?;
    }
    fs::write(
        root.join(SHARED_EDITED_FILE),
        shared_peer_source("Edited", 0),
    )?;
    let (mut session, _cold) = observed_with(|| live_session(root), pairing_work)?;
    let ((), edit) = observed_with(
        || {
            save_round(
                &mut session,
                root,
                SHARED_EDITED_FILE,
                |round| shared_peer_source("Edited", usize::from(round)),
                1,
            )
        },
        pairing_work,
    )?;
    let report = session.report();
    assert_eq!(report.files_analysed, peer_count.saturating_add(1));
    assert!(
        !report.clusters.is_empty(),
        "shared peers must form real duplicate clusters"
    );
    let fresh = live_session(root)?.report();
    assert_eq!(
        report.clusters,
        fresh.clusters,
        "incremental shared-bucket edit must match fresh ranks, IDs, mass, paths and exact occurrence ranges"
    );
    assert_eq!(report.literal_findings, fresh.literal_findings);
    assert_eq!(
        serde_json::to_value(&report.boilerplate_hints)?,
        serde_json::to_value(&fresh.boilerplate_hints)?
    );
    assert_eq!(
        serde_json::to_value(&report.metrics)?,
        serde_json::to_value(&fresh.metrics)?
    );
    Ok(edit)
}

/// [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] Editing one file that shares LSH
/// buckets with many unchanged peers (where the bucket's smallest member is
/// unchanged) must not re-scan every unchanged peer's star edge: `lsh_scanned`
/// stays constant whether 3 or 12 unchanged peers share those buckets.
#[test]
fn editing_a_file_in_a_shared_bucket_does_not_scale_lsh_scans_with_unchanged_peers() -> Result<()> {
    let small = shared_bucket_edit_work(SMALL_SHARED_PEERS)?;
    let large = shared_bucket_edit_work(LARGE_SHARED_PEERS)?;
    assert_eq!(
        large.lsh_scanned, small.lsh_scanned,
        "1-line edit in a shared bucket scaled lsh_scanned from {} ({SMALL_SHARED_PEERS} peers) to {} ({LARGE_SHARED_PEERS} peers); unchanged-centre buckets must not re-scan unchanged peers",
        small.lsh_scanned, large.lsh_scanned,
    );
    Ok(())
}

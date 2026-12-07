//! [DECISION-PAIRWISE-BOUND] [DECISION-MEMBER-WALK] The real server over
//! generated tables: it answers, reports only the planted copy, and marks
//! that copy in the editor while the tables stay clean.
//!
//! `deslop-lsp` 0.52.1 never published a report for a Flutter checkout: its
//! first pass held a core on the icon and coordinate tables. This opens the
//! built server on the same table shapes and reads back what an editor sees.

use std::{collections::BTreeSet, time::Duration};

use anyhow::{anyhow, Result};
use deslop_test_support::generated_tables::{
    write_workspace, TableRows, COPY_FILES, COPY_LINES, EDITED_COPY_FILE, ICON_TABLE_FILE,
    STRING_TABLE_FILE,
};
use serde_json::{json, Value};

use crate::common::{
    call, handshake, notification, reports::occurrence_paths, reports::report_clusters,
    spawn_lsp_guarded, wait_for_report_matching, workspace_file_uri, write_frame,
};

/// Enough rows that the 0.52.1 pass had 128 million row pairs in reach.
const ROWS: TableRows = TableRows {
    icons: 4_000,
    coordinates: 8_000,
    strings: 4_000,
};
/// Bounds a hang; says nothing about how fast analysis is.
const FIRST_REPORT_TIMEOUT: Duration = Duration::from_secs(300);
const DIAGNOSTIC: &str = "textDocument/diagnostic";
const CONFIG_CHANGED: &str = "workspace/didChangeConfiguration";
const CLUSTERS: &str = "clusters";
const KIND: &str = "kind";
const EXPECTED_CLUSTERS: usize = 2;
const KINDS: [&str; EXPECTED_CLUSTERS] = ["nearly_identical", "identical"];
/// The near copy starts at each ledger's header constant; diagnostics count
/// lines from zero.
const NEAR_COPY_START_LINE: u64 = 1;
const EXACT_COPY_START_LINE: u64 = COPY_LINES.0.saturating_sub(1);
const COPY_END_LINE: u64 = COPY_LINES.1.saturating_sub(1);
const WARNING: u64 = 2;

type Wire = (
    std::process::ChildStdin,
    std::io::BufReader<std::process::ChildStdout>,
);

/// The published clusters, once the first pass has reported the copy.
fn first_report(wire: &mut Wire) -> Result<Value> {
    wait_for_report_matching(&mut wire.0, &mut wire.1, FIRST_REPORT_TIMEOUT, |report| {
        report
            .get(CLUSTERS)
            .and_then(Value::as_array)
            .is_some_and(|clusters| !clusters.is_empty())
    })
}

/// The diagnostics an editor pulls for `file`: `(start line, end line, severity)`.
fn pulled(wire: &mut Wire, root: &std::path::Path, file: &str) -> Result<Vec<(u64, u64, u64)>> {
    let uri = workspace_file_uri(root, file)?;
    let response = call(
        &mut wire.0,
        &mut wire.1,
        DIAGNOSTIC,
        &json!({"textDocument": {"uri": uri}}),
    )?;
    response
        .pointer("/result/items")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("diagnostic response must contain items: {response}"))?
        .iter()
        .map(|item| {
            let line = |pointer: &str| item.pointer(pointer).and_then(Value::as_u64);
            line("/range/start/line")
                .zip(line("/range/end/line"))
                .zip(line("/severity"))
                .map(|((start, end), severity)| (start, end, severity))
                .ok_or_else(|| anyhow!("diagnostic without a range or severity: {item}"))
        })
        .collect()
}

#[test]
fn the_server_reports_the_planted_copy_and_marks_only_the_ledgers() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    write_workspace(workspace.path(), ROWS)?;
    let (_guard, mut stdin, mut stdout) = spawn_lsp_guarded(workspace.path())?;
    let _init = handshake(&mut stdin, &mut stdout)?;
    let mut wire = (stdin, stdout);

    let report = first_report(&mut wire)?;
    let clusters = report_clusters(&report)?;
    let kinds: Vec<_> = clusters
        .iter()
        .filter_map(|cluster| cluster.get(KIND).and_then(Value::as_str))
        .collect();
    assert_eq!(kinds, KINDS, "only the ledger copy is a duplicate");
    let ledgers: BTreeSet<String> = COPY_FILES
        .iter()
        .chain(&[EDITED_COPY_FILE])
        .map(|file| (*file).to_owned())
        .collect();
    assert_eq!(
        occurrence_paths(&report)?,
        ledgers,
        "no table row is reported"
    );

    let settings = json!({"settings": {"deslop": {"diagnostics": {"enabled": true}}}});
    write_frame(&mut wire.0, &notification(CONFIG_CHANGED, &settings)?)?;
    let near = (NEAR_COPY_START_LINE, COPY_END_LINE, WARNING);
    let exact = (EXACT_COPY_START_LINE, COPY_END_LINE, WARNING);
    for copy in COPY_FILES {
        assert_eq!(pulled(&mut wire, workspace.path(), copy)?, [near, exact]);
    }
    assert_eq!(
        pulled(&mut wire, workspace.path(), EDITED_COPY_FILE)?,
        [near]
    );
    for table in [ICON_TABLE_FILE, STRING_TABLE_FILE] {
        assert_eq!(pulled(&mut wire, workspace.path(), table)?, []);
    }
    Ok(())
}

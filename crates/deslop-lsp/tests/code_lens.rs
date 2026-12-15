//! [LSP-CODE-LENS] The clone badge sits at the first line of every
//! occurrence in the requested file: one lens per occurrence, anchored
//! where that duplicate starts, so a reader scrolled to the clone sees it
//! ([VSIX-CODE-LENS]). Drives the real `deslop-lsp` binary over stdio.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use crate::common::{
    json_array, json_str, json_u64, notification,
    reports::{report_clusters, wait_for_report},
    session::FixtureSession,
    write_frame,
};

const CODE_LENS: &str = "textDocument/codeLens";
const DIAGNOSTIC: &str = "textDocument/diagnostic";
const CONFIG_CHANGED: &str = "workspace/didChangeConfiguration";
const JUMP_COMMAND: &str = "deslop.jumpToNextOccurrence";
const JUMP_ACTION_SUFFIX: &str = " — jump to next";
/// Three near-identical tier methods in one file, none of them at line 1.
/// Bronze's and Silver's bodies after the label (lines 6–11 and 17–22)
/// are byte for byte the same; Gold's ceiling differs.
const FIXTURE: &str = "csharp-merge-defaults";
const FIXTURE_FILE: &str = "Tiers.cs";
/// One-based (first, last) lines of `ApplyBronze`, `ApplySilver` and
/// `ApplyGold`, as the engine reports them.
const METHOD_SPANS: [(u64, u64); 3] = [(3, 12), (14, 23), (25, 34)];
/// The identical interior Bronze and Silver share: a stronger subset the
/// fold publishes beside the near-miss methods ([CLONE-KIND-FOLD]).
const IDENTICAL_SPANS: [(u64, u64); 2] = [(6, 11), (17, 22)];
const METHODS_TITLE_PREFIX: &str = "Nearly identical code × 3 — mass ";
const IDENTICAL_TITLE_PREFIX: &str = "Identical code × 2 — mass ";
const METHODS_CLUSTER: usize = 0;
const IDENTICAL_CLUSTER: usize = 1;
/// Every lens in the file, in line order: (first line, title prefix,
/// cluster position in the report, occurrence index in that cluster).
const LENSES: [(u64, &str, usize, usize); 5] = [
    (3, METHODS_TITLE_PREFIX, METHODS_CLUSTER, 0),
    (6, IDENTICAL_TITLE_PREFIX, IDENTICAL_CLUSTER, 0),
    (14, METHODS_TITLE_PREFIX, METHODS_CLUSTER, 1),
    (17, IDENTICAL_TITLE_PREFIX, IDENTICAL_CLUSTER, 1),
    (25, METHODS_TITLE_PREFIX, METHODS_CLUSTER, 2),
];
const FIRST_COLUMN: u64 = 0;
/// Holds a file named like [`FIXTURE_FILE`] with nothing duplicated in it.
const NAMESAKE_FOLDER: &str = "sub";
const NAMESAKE_FILE: &str = "sub/Tiers.cs";
const NAMESAKE_SOURCE: &str = "class Holder { string name; }\n";

/// True once the published report holds clusters.
fn has_clusters(report: &Value) -> bool {
    report_clusters(report).is_ok_and(|clusters| !clusters.is_empty())
}

/// A session on the fixture once its first analysis pass has published
/// clusters, with that first report.
fn settled_session() -> Result<(FixtureSession, Value)> {
    let mut session = FixtureSession::open(FIXTURE)?;
    let report = wait_for_report(&mut session.stdin, &mut session.stdout, has_clusters)?;
    Ok((session, report))
}

/// The `textDocument` params naming the fixture file in `session`.
fn document_params(session: &FixtureSession) -> Result<Value> {
    Ok(json!({ "textDocument": { "uri": session.file_uri(FIXTURE_FILE)?.as_str() } }))
}

/// The (first, last) lines of every occurrence of `cluster`.
fn spans(cluster: &Value) -> Result<Vec<(u64, u64)>> {
    json_array(cluster, "/occurrences")?
        .iter()
        .map(|occurrence| {
            Ok((
                json_u64(occurrence, "/start_line")?,
                json_u64(occurrence, "/end_line")?,
            ))
        })
        .collect()
}

/// Lenses or diagnostics sorted by their first line.
fn by_line(items: &[Value]) -> Vec<Value> {
    let mut sorted = items.to_vec();
    sorted.sort_by_key(|item| json_u64(item, "/range/start/line").unwrap_or(u64::MAX));
    sorted
}

#[test]
fn one_lens_per_occurrence_anchored_at_the_occurrence_first_line() -> Result<()> {
    let (mut session, report) = settled_session()?;

    // Pin the fixture the lenses are projected from: the three methods,
    // then the identical interior two of them share, every occurrence
    // starting below line 1.
    let clusters = report_clusters(&report)?;
    let [methods, identical] = clusters.as_slice() else {
        return Err(anyhow!(
            "expected the methods and their identical interior: {report}"
        ));
    };
    assert_eq!(
        spans(methods)?,
        METHOD_SPANS,
        "the three tier methods rank first, in file order: {methods}"
    );
    assert_eq!(json_str(methods, "/kind")?, "nearly_identical", "{methods}");
    assert_eq!(
        spans(identical)?,
        IDENTICAL_SPANS,
        "Bronze's and Silver's identical interior is its own finding: {identical}"
    );
    assert_eq!(json_str(identical, "/kind")?, "identical", "{identical}");
    let cluster_ids = [json_str(methods, "/id")?, json_str(identical, "/id")?];

    let response = session.call(CODE_LENS, &document_params(&session)?)?;
    let lenses = by_line(json_array(&response, "/result")?);
    assert_eq!(
        lenses.len(),
        LENSES.len(),
        "one lens per occurrence in the file: {response}"
    );

    for (lens, (start_line, title_prefix, cluster, index)) in lenses.iter().zip(LENSES) {
        let expected_line = start_line - 1;
        assert_eq!(
            json_u64(lens, "/range/start/line")?,
            expected_line,
            "[LSP-CODE-LENS] lens {index} sits at the first line of its occurrence: {lens}"
        );
        assert_eq!(
            json_u64(lens, "/range/end/line")?,
            expected_line,
            "the lens anchor is a single line: {lens}"
        );
        assert_eq!(
            json_u64(lens, "/range/start/character")?,
            FIRST_COLUMN,
            "the lens anchors at column zero: {lens}"
        );
        assert_eq!(
            json_str(lens, "/command/command")?,
            JUMP_COMMAND,
            "the lens navigates via Deslop's own command: {lens}"
        );
        assert_eq!(
            lens.pointer("/command/arguments"),
            cluster_ids
                .get(cluster)
                .map(|id| json!([id, index]))
                .as_ref(),
            "the lens names its cluster and occurrence index: {lens}"
        );
        let title = json_str(lens, "/command/title")?;
        assert!(
            title.starts_with(title_prefix) && title.ends_with(JUMP_ACTION_SUFFIX),
            "the lens states the clone kind, count and mass, then the jump action: {title}"
        );
    }
    Ok(())
}

/// [LSP-CODE-LENS] [LSP-DIAGNOSTICS] The lens and the diagnostic are two
/// views of one occurrence: same first line, same description. Diagnostics
/// are opt-in, so the pull is empty until the setting turns them on.
#[test]
fn lens_and_diagnostic_sit_on_the_same_line_and_say_the_same_thing() -> Result<()> {
    let (mut session, _report) = settled_session()?;
    let document = document_params(&session)?;

    let before = session.call(DIAGNOSTIC, &document)?;
    assert_eq!(
        json_array(&before, "/result/items")?.len(),
        0,
        "diagnostics are off by default: {before}"
    );

    let settings = json!({ "settings": { "deslop": { "diagnostics": { "enabled": true } } } });
    write_frame(
        &mut session.stdin,
        &notification(CONFIG_CHANGED, &settings)?,
    )?;
    let items = by_line(json_array(
        &session.call(DIAGNOSTIC, &document)?,
        "/result/items",
    )?);
    let lenses = by_line(json_array(&session.call(CODE_LENS, &document)?, "/result")?);
    assert_eq!(
        items.len(),
        LENSES.len(),
        "one diagnostic per occurrence: {items:?}"
    );
    assert_eq!(
        lenses.len(),
        LENSES.len(),
        "one lens per occurrence: {lenses:?}"
    );

    for ((item, lens), (start_line, title_prefix, _, _)) in items.iter().zip(&lenses).zip(LENSES) {
        let lens_line = json_u64(lens, "/range/start/line")?;
        assert_eq!(
            lens_line,
            start_line - 1,
            "the lens sits on the occurrence: {lens}"
        );
        assert_eq!(
            json_u64(item, "/range/start/line")?,
            lens_line,
            "the diagnostic starts where the lens sits: {item}"
        );
        let message = json_str(item, "/message")?;
        assert!(
            message.starts_with(title_prefix),
            "the diagnostic states its own cluster's kind and count: {item}"
        );
        let expected_title = format!("{message}{JUMP_ACTION_SUFFIX}");
        assert_eq!(
            json_str(lens, "/command/title")?,
            expected_title,
            "the lens says what the diagnostic says, plus the jump action: {lens}"
        );
        assert_eq!(
            item.pointer("/data/cluster_id"),
            lens.pointer("/command/arguments/0"),
            "both name the same cluster: {item}"
        );
    }
    Ok(())
}

/// [LIVE-FILE-LOOKUP] A file in a folder that shares the name of a duplicated
/// file at the root carries none of that file's badges or findings (gh #718).
#[test]
fn a_namesake_in_another_folder_carries_no_badges_or_findings() -> Result<()> {
    let (mut session, _report) = settled_session()?;
    let namesake = session.workspace.path().join(NAMESAKE_FILE);
    std::fs::create_dir_all(session.workspace.path().join(NAMESAKE_FOLDER))?;
    std::fs::write(&namesake, NAMESAKE_SOURCE)?;
    let params = json!({ "textDocument": { "uri": session.file_uri(NAMESAKE_FILE)?.as_str() } });
    let lenses = session.call(CODE_LENS, &params)?;
    assert_eq!(json_array(&lenses, "/result")?.len(), 0, "{lenses}");
    let findings = session.call(DIAGNOSTIC, &params)?;
    assert_eq!(
        json_array(&findings, "/result/items")?.len(),
        0,
        "{findings}"
    );

    let params = document_params(&session)?;
    let lenses = session.call(CODE_LENS, &params)?;
    assert_eq!(
        json_array(&lenses, "/result")?.len(),
        LENSES.len(),
        "{lenses}"
    );
    Ok(())
}

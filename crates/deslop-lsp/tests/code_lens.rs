//! [LSP-CODE-LENS] The clone badge sits at the first line of every
//! occurrence in the requested file: one lens per occurrence, anchored
//! where that duplicate starts, so a reader scrolled to the clone sees it
//! ([VSIX-CODE-LENS]). Drives the real `deslop-lsp` binary over stdio.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use crate::common::{
    call, handshake, notification,
    reports::{report_clusters, wait_for_report},
    spawn_lsp_on_fixture_guarded, workspace_file_uri, write_frame,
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

/// Reads `pointer` from `value` as an unsigned integer.
fn number_at(value: &Value, pointer: &str) -> Result<u64> {
    value
        .pointer(pointer)
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow!("{pointer} is not a number: {value}"))
}

/// Reads `pointer` from `value` as a string.
fn text_at<'a>(value: &'a Value, pointer: &str) -> Result<&'a str> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("{pointer} is not a string: {value}"))
}

/// The (first, last) lines of every occurrence of `cluster`.
fn spans(cluster: &Value) -> Result<Vec<(u64, u64)>> {
    cluster
        .pointer("/occurrences")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("cluster carries occurrences: {cluster}"))?
        .iter()
        .map(|occurrence| {
            Ok((
                number_at(occurrence, "/start_line")?,
                number_at(occurrence, "/end_line")?,
            ))
        })
        .collect()
}

/// Lenses or diagnostics sorted by their first line.
fn by_line(items: &[Value]) -> Vec<Value> {
    let mut sorted = items.to_vec();
    sorted.sort_by_key(|item| number_at(item, "/range/start/line").unwrap_or(u64::MAX));
    sorted
}

#[test]
fn one_lens_per_occurrence_anchored_at_the_occurrence_first_line() -> Result<()> {
    let (workspace, _guard, mut stdin, mut stdout) = spawn_lsp_on_fixture_guarded(FIXTURE)?;
    let _init = handshake(&mut stdin, &mut stdout)?;
    let report = wait_for_report(&mut stdin, &mut stdout, |report| {
        report_clusters(report).is_ok_and(|clusters| !clusters.is_empty())
    })?;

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
    assert_eq!(text_at(methods, "/kind")?, "nearly_identical", "{methods}");
    assert_eq!(
        spans(identical)?,
        IDENTICAL_SPANS,
        "Bronze's and Silver's identical interior is its own finding: {identical}"
    );
    assert_eq!(text_at(identical, "/kind")?, "identical", "{identical}");
    let cluster_ids = [text_at(methods, "/id")?, text_at(identical, "/id")?];

    let response = call(
        &mut stdin,
        &mut stdout,
        CODE_LENS,
        &json!({ "textDocument": { "uri": workspace_file_uri(workspace.path(), FIXTURE_FILE)? } }),
    )?;
    let lenses = by_line(
        response
            .pointer("/result")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("code lens result missing: {response}"))?,
    );
    assert_eq!(
        lenses.len(),
        LENSES.len(),
        "one lens per occurrence in the file: {response}"
    );

    for (lens, (start_line, title_prefix, cluster, index)) in lenses.iter().zip(LENSES) {
        let expected_line = start_line - 1;
        assert_eq!(
            number_at(lens, "/range/start/line")?,
            expected_line,
            "[LSP-CODE-LENS] lens {index} sits at the first line of its occurrence: {lens}"
        );
        assert_eq!(
            number_at(lens, "/range/end/line")?,
            expected_line,
            "the lens anchor is a single line: {lens}"
        );
        assert_eq!(
            number_at(lens, "/range/start/character")?,
            FIRST_COLUMN,
            "the lens anchors at column zero: {lens}"
        );
        assert_eq!(
            text_at(lens, "/command/command")?,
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
        let title = text_at(lens, "/command/title")?;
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
    let (workspace, _guard, mut stdin, mut stdout) = spawn_lsp_on_fixture_guarded(FIXTURE)?;
    let _init = handshake(&mut stdin, &mut stdout)?;
    let _report = wait_for_report(&mut stdin, &mut stdout, |report| {
        report_clusters(report).is_ok_and(|clusters| !clusters.is_empty())
    })?;
    let document =
        json!({ "textDocument": { "uri": workspace_file_uri(workspace.path(), FIXTURE_FILE)? } });

    let before = call(&mut stdin, &mut stdout, DIAGNOSTIC, &document)?;
    assert_eq!(
        before
            .pointer("/result/items")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0),
        "diagnostics are off by default: {before}"
    );

    let settings = json!({ "settings": { "deslop": { "diagnostics": { "enabled": true } } } });
    write_frame(&mut stdin, &notification(CONFIG_CHANGED, &settings)?)?;
    let diagnostics = call(&mut stdin, &mut stdout, DIAGNOSTIC, &document)?;
    let items = by_line(
        diagnostics
            .pointer("/result/items")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("diagnostic items missing: {diagnostics}"))?,
    );

    let lenses = call(&mut stdin, &mut stdout, CODE_LENS, &document)?;
    let lenses = by_line(
        lenses
            .pointer("/result")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("code lens result missing: {lenses}"))?,
    );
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
        let lens_line = number_at(lens, "/range/start/line")?;
        assert_eq!(
            lens_line,
            start_line - 1,
            "the lens sits on the occurrence: {lens}"
        );
        assert_eq!(
            number_at(item, "/range/start/line")?,
            lens_line,
            "the diagnostic starts where the lens sits: {item}"
        );
        let message = text_at(item, "/message")?;
        assert!(
            message.starts_with(title_prefix),
            "the diagnostic states its own cluster's kind and count: {item}"
        );
        let expected_title = format!("{message}{JUMP_ACTION_SUFFIX}");
        assert_eq!(
            text_at(lens, "/command/title")?,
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

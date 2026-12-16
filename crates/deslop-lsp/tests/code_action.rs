//! E2E coverage for the `refactor.extract` code action
//! ([AUTOFIX-EXTRACT-CODE-ACTION], [AUTOFIX-EXTRACT-WORKSPACE-EDIT],
//! [AUTOFIX-EXTRACT-TESTING] case 1 + naming case 4).
//!
//! Spawns the real `deslop-lsp` binary on a fixture workspace, requests
//! code actions inside a duplicated method body, applies the returned
//! `WorkspaceEdit` client-side, and asserts the resulting buffer
//! matches the shared golden snapshot.

use std::{fs, path::PathBuf, time::Instant};

use anyhow::{anyhow, ensure, Context, Result};
use common::{
    session::{FixtureSession, CONSOLIDATE_OFFER_TITLE, MERGE_OFFER_TITLE},
    ANALYSIS_TIMEOUT, POLL_INTERVAL,
};
use deslop_test_support::lsp_position::apply_text_edits;
use serde_json::{json, Value};

use crate::common;

/// Lines typed above the first clone and never saved.
const UNSAVED_LINES: &str = "// first unsaved line\n// second unsaved line\n";
const UNSAVED_LINE_COUNT: u32 = 2;

/// Golden files live beside this test per [AUTOFIX-EXTRACT-TESTING].
fn golden(name: &str) -> PathBuf {
    deslop_test_support::fixtures::code_action_golden(name)
}

/// Requires `applied` to equal the golden `golden_name`, for `why`.
fn assert_matches_golden(applied: &str, golden_name: &str, why: &str) -> Result<()> {
    let expected = fs::read_to_string(golden(golden_name)).context("golden")?;
    ensure!(applied == expected, "{why}.\n--- applied ---\n{applied}");
    Ok(())
}

/// [AUTOFIX-EXTRACT-TESTING] case 1: a C# fixture with two
/// byte-identical method bodies offers `refactor.extract`; applying the
/// returned edit produces the golden buffer; the helper name embeds the
/// cluster id (case 4).
#[test]
fn csharp_type1_fixture_offers_and_applies_extract_action() -> Result<()> {
    let mut session = FixtureSession::open("csharp-extract-type1")?;
    let kinds = session
        .init
        .pointer("/result/capabilities/codeActionProvider/codeActionKinds")
        .and_then(Value::as_array)
        .context("codeActionProvider advertised")?;
    ensure!(
        kinds
            == &vec![
                Value::String("refactor.extract".into()),
                Value::String("refactor.rewrite".into())
            ],
        "capability must advertise extract + rewrite kinds, got {kinds:?}"
    );
    ensure!(
        session
            .init
            .pointer("/result/capabilities/codeActionProvider/resolveProvider")
            == Some(&Value::Bool(true)),
        "lazy resolve must be advertised ([AUTOFIX-MERGE-CODE-ACTION])"
    );

    let uri = session.file_uri("InvoiceMath.cs")?;
    // Lines 4..6 sit inside the first duplicated method body.
    let actions = session.wait_for_actions("InvoiceMath.cs", (4, 6))?;

    let action = actions
        .iter()
        .find(|action| {
            action.pointer("/title").and_then(Value::as_str)
                == Some("Extract identical code to shared method")
        })
        .context("extract action present")?;
    ensure!(
        action.pointer("/kind").and_then(Value::as_str) == Some("refactor.extract"),
        "action kind must be refactor.extract"
    );

    let edits = action
        .pointer(&format!(
            "/edit/changes/{}",
            uri.as_str().replace('/', "~1")
        ))
        .and_then(Value::as_array)
        .cloned()
        .context("edit targets the fixture document")?;
    ensure!(
        edits.len() == 3,
        "one insertion plus two call-site rewrites expected, got {}",
        edits.len()
    );
    let inserted = edits
        .iter()
        .filter_map(|edit| edit.pointer("/newText").and_then(Value::as_str))
        .find(|text| text.contains("private static"))
        .context("helper insertion present")?;
    ensure!(
        inserted.contains("ExtractedFromCluster_"),
        "helper name must embed the cluster id prefix, got: {inserted}"
    );

    let file = session.workspace.path().join("InvoiceMath.cs");
    let source = fs::read_to_string(&file).context("fixture source")?;
    let applied = apply_text_edits(&source, &edits)?;
    assert_matches_golden(
        &applied,
        "InvoiceMath.applied.cs",
        "applied buffer must match the shared golden",
    )
}

/// [LIVE-OPEN-BUFFERS] [AUTOFIX-EXTRACT-CODE-ACTION] Offsets, range and edits
/// all describe the unsaved text the report analysed, never the file on disk.
#[test]
fn unsaved_lines_above_a_clone_shift_the_extract_edit_with_them() -> Result<()> {
    let mut session = FixtureSession::open("csharp-extract-type1")?;
    let uri = session.file_uri("InvoiceMath.cs")?;
    let saved_actions = session.wait_for_actions("InvoiceMath.cs", (4, 6))?;
    ensure!(!saved_actions.is_empty(), "the saved file offers an action");
    let saved = fs::read_to_string(session.workspace.path().join("InvoiceMath.cs"))?;
    let unsaved = format!("{UNSAVED_LINES}{saved}");
    let open = common::notification(
        "textDocument/didOpen",
        &json!({"textDocument": {
            "uri": uri.as_str(), "languageId": "csharp", "version": 1, "text": unsaved,
        }}),
    )?;
    common::write_frame(&mut session.stdin, &open)?;
    let shifted = (4 + UNSAVED_LINE_COUNT, 6 + UNSAVED_LINE_COUNT);
    let edits = wait_for_extract_at(&mut session, shifted, UNSAVED_LINE_COUNT)?;
    let applied = apply_text_edits(&unsaved, &edits)?;
    let golden = fs::read_to_string(golden("InvoiceMath.applied.cs")).context("golden")?;
    ensure!(
        applied == format!("{UNSAVED_LINES}{golden}"),
        "the edit must apply to the unsaved text.\n--- applied ---\n{applied}"
    );
    Ok(())
}

/// Polls until the extract action's edits sit below the unsaved lines, which
/// proves the analysis of the unsaved text has reached the report.
fn wait_for_extract_at(
    session: &mut FixtureSession,
    lines: (u32, u32),
    first_line: u32,
) -> Result<Vec<Value>> {
    let params = session.code_action_params("InvoiceMath.cs", lines)?;
    let deadline = Instant::now()
        .checked_add(ANALYSIS_TIMEOUT)
        .unwrap_or_else(Instant::now);
    loop {
        let response = session.call("textDocument/codeAction", &params)?;
        let edits = extract_edits(&response);
        let below = |edit: &Value| {
            edit.pointer("/range/start/line").and_then(Value::as_u64) >= Some(u64::from(first_line))
        };
        if !edits.is_empty() && edits.iter().all(below) {
            return Ok(edits);
        }
        ensure!(
            Instant::now() < deadline,
            "no extract action addressed the unsaved text within {ANALYSIS_TIMEOUT:?}: {response}"
        );
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// The text edits of the first `refactor.extract` action in `response`.
fn extract_edits(response: &Value) -> Vec<Value> {
    response
        .pointer("/result")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|action| action.pointer("/kind").and_then(Value::as_str) == Some("refactor.extract"))
        .and_then(|action| action.pointer("/edit/changes"))
        .and_then(Value::as_object)
        .and_then(|changes| changes.values().next())
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Compact end-to-end scenario shared by the Rust and Python cases
/// ([AUTOFIX-EXTRACT-TESTING] case 2): action offered inside the first
/// duplicated body, applied edit matches the shared golden.
fn assert_language_case(
    fixture_name: &str,
    file_name: &str,
    body_lines: (u32, u32),
    golden_name: &str,
) -> Result<()> {
    let mut session = FixtureSession::open(fixture_name)?;
    let uri = session.file_uri(file_name)?;
    let actions = session.wait_for_actions(file_name, body_lines)?;
    let edits = actions
        .iter()
        .find_map(|action| {
            action
                .pointer(&format!(
                    "/edit/changes/{}",
                    uri.as_str().replace('/', "~1")
                ))
                .and_then(Value::as_array)
        })
        .cloned()
        .context("extract action carries edits for the fixture document")?;
    let file = session.workspace.path().join(file_name);
    let source = fs::read_to_string(&file).context("fixture source")?;
    let applied = apply_text_edits(&source, &edits)?;
    let expected = fs::read_to_string(golden(golden_name)).context("golden")?;
    ensure!(
        applied == expected,
        "{fixture_name}: applied buffer must match golden.\n--- applied ---\n{applied}"
    );
    Ok(())
}

/// [AUTOFIX-EXTRACT-TESTING] case 2 (Rust): free function + `DeslopTodo`
/// alias inserted at module scope, both occurrences become calls.
#[test]
fn rust_type1_fixture_offers_and_applies_extract_action() -> Result<()> {
    assert_language_case(
        "rust-extract-type1",
        "metrics.rs",
        (1, 3),
        "metrics.applied.rs",
    )
}

/// [AUTOFIX-EXTRACT-TESTING] case 2 (Python): module-scope `def` with
/// PEP 8 spacing, both occurrences become calls.
#[test]
fn python_type1_fixture_offers_and_applies_extract_action() -> Result<()> {
    assert_language_case(
        "python-extract-type1",
        "metrics.py",
        (1, 3),
        "metrics.applied.py",
    )
}

/// Polls `deslop/reportGet` until the first analysis pass lands, so a
/// negative code-action assertion is made against a live report rather
/// than an empty boot-time snapshot.
fn wait_for_analysis(session: &mut FixtureSession) -> Result<()> {
    let deadline = Instant::now()
        .checked_add(ANALYSIS_TIMEOUT)
        .unwrap_or_else(Instant::now);
    loop {
        let report = session.call("deslop/reportGet", &json!({}))?;
        if common::cluster_count(&report) > 0 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(anyhow!(
                "analysis produced no clusters within {ANALYSIS_TIMEOUT:?}"
            ));
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// Negative-path scenario ([AUTOFIX-EXTRACT-TESTING] case 3): the
/// fixture's clusters exist, yet no extract action is offered anywhere
/// in the file.
fn assert_no_action_over_file(fixture_name: &str, file_name: &str) -> Result<()> {
    let mut session = FixtureSession::open(fixture_name)?;
    wait_for_analysis(&mut session)?;
    let params = session.code_action_params(file_name, (0, 40))?;
    let response = session.call("textDocument/codeAction", &params)?;
    let result = response.pointer("/result").context("result present")?;
    let extract_offered = result.as_array().is_some_and(|actions| {
        actions.iter().any(|action| {
            action.pointer("/kind").and_then(Value::as_str) == Some("refactor.extract")
        })
    });
    ensure!(
        !extract_offered,
        "{fixture_name}: the verbatim extract action must not be offered          (these clusters belong to [AUTOFIX-MERGE] / [AUTOFIX-CONSOLIDATE]), got {result}"
    );
    Ok(())
}

/// Type-2 (renamed identifiers inside the bodies) offers no verbatim
/// action — that cluster belongs to [AUTOFIX-MERGE].
#[test]
fn type2_fixture_offers_no_action() -> Result<()> {
    assert_no_action_over_file("csharp-extract-type2", "RateMath.cs")
}

/// Cross-file identical definitions offer no verbatim action — that
/// cluster belongs to [AUTOFIX-CONSOLIDATE].
#[test]
fn cross_file_fixture_offers_no_action() -> Result<()> {
    assert_no_action_over_file("csharp-extract-crossfile", "InvoiceTotals.cs")
}

/// Same-file occurrences in two different classes offer no action
/// ([AUTOFIX-EXTRACT-PRECONDITIONS] rule 4).
#[test]
fn cross_class_fixture_offers_no_action() -> Result<()> {
    assert_no_action_over_file("csharp-extract-crossclass", "Totals.cs")
}

/// A range that touches no cluster occurrence (the class declaration
/// line) yields no action — the server returns an empty result, never
/// a partial edit ([AUTOFIX-EXTRACT-CODE-ACTION]).
#[test]
fn range_outside_occurrences_offers_no_action() -> Result<()> {
    let mut session = FixtureSession::open("csharp-extract-type1")?;
    // First wait until analysis is live (the in-body range offers an
    // action), then probe the class-declaration line.
    let _ready = session.wait_for_actions("InvoiceMath.cs", (4, 6))?;

    let outside = session.code_action_params("InvoiceMath.cs", (0, 0))?;
    let response = session.call("textDocument/codeAction", &outside)?;
    let result = response.pointer("/result").context("result present")?;
    ensure!(
        result.is_null(),
        "class-declaration line must offer no extract action, got {result}"
    );
    Ok(())
}

/// [AUTOFIX-MERGE-CODE-ACTION]: the leaf-gap fixture offers a lazily
/// resolved `refactor.rewrite`; `codeAction/resolve` attaches the
/// transactional edit; applying it matches the merge golden.
#[test]
fn merge_fixture_offers_and_resolves_rewrite_action() -> Result<()> {
    let mut session = FixtureSession::open("csharp-merge-leafgap")?;
    let resolved = session.resolved_offer("RateLimits.cs", (4, 6), MERGE_OFFER_TITLE)?;
    let edits = resolved
        .pointer("/result/edit/documentChanges/0/edits")
        .and_then(Value::as_array)
        .cloned()
        .context("resolve attaches the transactional edit")?;
    ensure!(
        edits.len() == 3,
        "insertion + two rewrites, got {}",
        edits.len()
    );
    let file = session.workspace.path().join("RateLimits.cs");
    let source = fs::read_to_string(&file)?;
    let applied = apply_text_edits(&source, &edits)?;
    assert_matches_golden(
        &applied,
        "RateLimits.merged.cs",
        "resolved merge must match the shared golden",
    )
}

/// A resolved action carries its edit or its refusal, never both: `pointer`
/// is the half that must be missing.
fn ensure_absent(resolved: &Value, pointer: &str) -> Result<()> {
    ensure!(
        resolved.pointer(pointer).is_none(),
        "the resolved action must not carry `{pointer}`: {resolved}"
    );
    Ok(())
}

/// [AUTOFIX-CONSOLIDATE-SURFACE] The cross-file Rust fixture holds
/// one byte-identical `normalise_labels` in two sibling modules whose
/// other definitions differ. The cluster is the function itself, not
/// the module around it ([FUSED-SHARED-SUBTREE-ECHO]), so the
/// definition-run gate sees one symbol on each side and the
/// consolidation resolves to a transactional edit: the duplicate module
/// imports the canonical definition and drops its own copy, and its
/// differing neighbour stays untouched ([AUTOFIX-CONSOLIDATE-GATE] v1.1,
/// [AUTOFIX-CONSOLIDATE-EDIT]). The mechanical edit path is pinned by
/// the synthetic consolidation suites in
/// `deslop-core/tests/refactor_consolidate.rs`.
#[test]
fn cross_file_fixture_offers_and_resolves_consolidate_action() -> Result<()> {
    let mut session = FixtureSession::open("rust-consolidate")?;
    let resolved = session.resolved_offer("pricing_b.rs", (2, 5), CONSOLIDATE_OFFER_TITLE)?;
    ensure_absent(&resolved, "/result/disabled")?;
    let changes = resolved
        .pointer("/result/edit/documentChanges")
        .and_then(Value::as_array)
        .context("resolve attaches the transactional edit")?;
    let edits = changes
        .iter()
        .find(|change| {
            change
                .pointer("/textDocument/uri")
                .and_then(Value::as_str)
                .is_some_and(|target| target.ends_with("pricing_b.rs"))
        })
        .and_then(|change| change.pointer("/edits"))
        .and_then(Value::as_array)
        .cloned()
        .context("the duplicate module is rewritten")?;
    let source = fs::read_to_string(session.workspace.path().join("pricing_b.rs"))?;
    let applied = apply_text_edits(&source, &edits)?;
    for (text, kept, outcome) in [
        (
            "use crate::pricing_a::normalise_labels;",
            true,
            "the duplicate module imports the canonical definition",
        ),
        (
            "fn normalise_labels",
            false,
            "the duplicate definition is deleted",
        ),
        (
            "fn describe_ledger",
            true,
            "the module's own differing definition survives",
        ),
    ] {
        ensure!(applied.contains(text) == kept, "{outcome}:\n{applied}");
    }
    Ok(())
}

/// Resolving a drifted cluster disables the action with the routing
/// reason instead of attaching an edit. The two methods are one shape
/// and the content gate admits them as one same-file cluster; the
/// merge then refuses because the differing `ceiling` literals are an
/// integer and a real — a leaf drift no helper parameter can carry
/// ([AUTOFIX-MERGE-GATE]).
#[test]
fn drifted_fixture_resolve_disables_with_reason() -> Result<()> {
    let mut session = FixtureSession::open("csharp-merge-leafdrift")?;
    let resolved = session.resolved_offer("DriftLimits.cs", (4, 6), MERGE_OFFER_TITLE)?;
    ensure_absent(&resolved, "/result/edit")?;
    let reason = resolved
        .pointer("/result/disabled/reason")
        .and_then(Value::as_str)
        .context("refusal reason surfaces on the action")?;
    ensure!(
        reason.contains("type"),
        "the refusal names the literal type drift, got `{reason}`"
    );
    Ok(())
}

/// [AUTOFIX-CONSOLIDATE-SURFACE] / #350: a cross-file duplicate whose
/// canonical definition is private cannot be consolidated mechanically; the
/// action must not be offered when preconditions already guarantee refusal.
#[test]
fn private_cross_file_duplicate_does_not_offer_consolidate_action() -> Result<()> {
    let mut session = FixtureSession::open("rust-consolidate")?;
    let pub_actions = session.wait_for_actions("pricing_b.rs", (2, 5))?;
    ensure!(
        pub_actions
            .iter()
            .any(|action| action.pointer("/title").and_then(Value::as_str)
                == Some(CONSOLIDATE_OFFER_TITLE)),
        "control: public cross-file duplicate must offer consolidate action: {pub_actions:?}"
    );
    for file in ["pricing_a.rs", "pricing_b.rs"] {
        let path = session.workspace.path().join(file);
        let private = fs::read_to_string(&path)?.replace("pub fn ", "fn ");
        fs::write(&path, private)?;
    }
    let _refreshed = session.call(
        "workspace/executeCommand",
        &json!({ "command": "deslop.lsp.refreshReport" }),
    )?;
    let report = session.call("deslop/reportGet", &json!({}))?;
    let clusters = report
        .pointer("/result/clusters")
        .and_then(Value::as_array)
        .context("report must carry clusters")?;
    ensure!(
        !clusters.is_empty(),
        "private duplicate must still be reported as a cluster: {report}"
    );
    let params = session.code_action_params("pricing_b.rs", (2, 5))?;
    let response = session.call("textDocument/codeAction", &params)?;
    let offered = response
        .pointer("/result")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|action| {
                action.pointer("/title").and_then(Value::as_str) == Some(CONSOLIDATE_OFFER_TITLE)
            })
        });
    ensure!(
        !offered,
        "private canonical duplicate must not offer consolidate action: {response}"
    );
    Ok(())
}

//! E2E proof of [LSP-NON-INTERFERENCE]: Deslop's LSP never registers,
//! answers, or slows the editor's standard language features — Go To
//! Definition (`textDocument/definition`), Hover (`textDocument/hover`),
//! and the rest belong exclusively to the editor's real language server.
//! Deslop contributes only additive surfaces (clone diagnostics + code
//! lens). Drives the real `deslop-lsp` binary over stdio — no mocked
//! transport.
//!
//! Regression guard: on a large Flutter/Windows codebase a
//! `definitionProvider` overload made VS Code's F12 spin (it waits for
//! every provider, and Deslop blocked on its in-flight analysis). The
//! structural fix is to advertise none of the standard providers at all,
//! which these tests pin.

use anyhow::{anyhow, ensure, Result};
use serde_json::{json, Value};

use crate::common::{
    at, at_pointer, call, cluster_count, copy_fixture, handshake, json_array, json_str, json_u64,
    notification, reports::wait_for_report, session::FixtureSession, spawn_lsp_guarded,
    write_frame,
};

const DEFINITION: &str = "textDocument/definition";
const HOVER: &str = "textDocument/hover";
const DIAGNOSTIC: &str = "textDocument/diagnostic";
const CODE_LENS: &str = "textDocument/codeLens";
const EXECUTE_COMMAND: &str = "workspace/executeCommand";
const REFRESH_COMMAND: &str = "deslop.lsp.refreshReport";
const REPORT_DELTA: &str = "deslop/reportDelta";
const REPORT_GET: &str = "deslop/reportGet";
const NO_CLUSTERS: usize = 0;
const NO_MASS: u64 = 0;
const CSHARP_FIXTURE: &str = "csharp-small";
const ALPHA_FILE: &str = "Alpha.cs";
/// A position inside the first duplicated method of `Alpha.cs`.
const CLONE_POSITION: (u32, u32) = (6, 12);
const SOLO_SOURCE: &str =
    "namespace Alpha { public class Solo { public int One() { return 1; } } }\n";

/// Every standard language-intelligence capability that belongs to the
/// editor's real language server and that Deslop must never advertise.
const FORBIDDEN_CAPABILITIES: &[&str] = &[
    "definitionProvider",
    "hoverProvider",
    "documentLinkProvider",
    "referencesProvider",
    "implementationProvider",
    "typeDefinitionProvider",
    "declarationProvider",
    "completionProvider",
    "renameProvider",
    "signatureHelpProvider",
    "documentFormattingProvider",
    "documentRangeFormattingProvider",
    "documentSymbolProvider",
];

/// Pair-signal words that no cluster surface may render
/// ([FUSED-PAIR-SIGNALS]).
const PAIR_SIGNAL_WORDS: [&str; 4] = ["structural", "agreement", "jaccard", "embedding"];

/// True when `text` renders no pair-signal word.
fn free_of_pair_signals(text: &str) -> bool {
    PAIR_SIGNAL_WORDS.iter().all(|word| !text.contains(word))
}

/// The `textDocument` params naming `Alpha.cs` in `session`.
fn alpha_document_params(session: &FixtureSession) -> Result<Value> {
    Ok(json!({ "textDocument": { "uri": session.file_uri(ALPHA_FILE)?.as_str() } }))
}

/// The `textDocument` + `position` params of a request at the clone in
/// `Alpha.cs`.
fn clone_position_params(session: &FixtureSession) -> Result<Value> {
    let (line, character) = CLONE_POSITION;
    Ok(json!({
        "textDocument": { "uri": session.file_uri(ALPHA_FILE)?.as_str() },
        "position": { "line": line, "character": character }
    }))
}

/// Polls `deslop/reportGet` until the analysis has produced at least one
/// cluster, so a diagnostic or lens pull has clone data to project.
fn wait_for_clusters(session: &mut FixtureSession) -> Result<()> {
    let _report = wait_for_report(&mut session.stdin, &mut session.stdout, has_clusters)?;
    Ok(())
}

/// True once the published report holds at least one cluster.
fn has_clusters(report: &Value) -> bool {
    at(report, "clusters")
        .as_array()
        .is_some_and(|clusters| !clusters.is_empty())
}

#[test]
fn initialize_advertises_no_standard_language_providers() -> Result<()> {
    let session = FixtureSession::open(CSHARP_FIXTURE)?;
    let caps = at_pointer(&session.init, "/result/capabilities");
    ensure!(
        caps.is_object(),
        "capabilities missing from initialize: {}",
        session.init
    );

    for forbidden in FORBIDDEN_CAPABILITIES {
        assert!(
            caps.get(forbidden).is_none_or(Value::is_null),
            "Deslop must NOT advertise the standard {forbidden} — registering it would let \
             Deslop intercept, override, or stall the editor's own feature: {caps}"
        );
    }

    // Positive control: the additive, Deslop-owned surfaces stay declared,
    // so removing the standard providers did not lobotomise the linter.
    assert!(
        caps.get("codeLensProvider").is_some(),
        "the additive clone code-lens must still be advertised: {caps}"
    );
    assert!(
        caps.get("executeCommandProvider").is_some(),
        "Deslop's own deslop.* commands must still be advertised: {caps}"
    );
    assert!(
        caps.get("diagnosticProvider").is_some(),
        "the additive clone diagnostics must still be advertised: {caps}"
    );
    Ok(())
}

#[test]
fn go_to_definition_is_never_answered_by_deslop() -> Result<()> {
    // F12 anywhere — including inside a clone range — must yield no Deslop
    // result, so the editor's own Go To Definition is the sole responder.
    let mut session = FixtureSession::open(CSHARP_FIXTURE)?;
    let response = session.call(DEFINITION, &clone_position_params(&session)?)?;
    assert!(
        definition_location(&response).is_none(),
        "Deslop must contribute no Go To Definition location — F12 belongs to the language server: {response}"
    );
    Ok(())
}

// Tests [LSP-HOVER]
#[test]
fn hover_is_never_answered_by_deslop() -> Result<()> {
    // Hover belongs to the editor's language server. The clone card is an
    // additive client-side provider in the VSIX, not an LSP hover.
    let mut session = FixtureSession::open(CSHARP_FIXTURE)?;
    let response = session.call(HOVER, &clone_position_params(&session)?)?;
    let has_contents = response
        .get("result")
        .filter(|result| !result.is_null())
        .and_then(|result| result.get("contents"))
        .is_some();
    assert!(
        !has_contents,
        "Deslop must contribute no hover contents — hover belongs to the language server: {response}"
    );
    Ok(())
}

#[test]
fn canonical_navigation_survives_via_additive_clone_diagnostics() -> Result<()> {
    // Removing the F12 overload must not cost the user canonical-occurrence
    // navigation: the additive clone diagnostic still links to the
    // canonical occurrence in the sibling file via `relatedInformation`.
    let mut session = FixtureSession::open(CSHARP_FIXTURE)?;
    wait_for_clusters(&mut session)?;
    // [SEVERITY-DIAGNOSTICS-GATE] Navigation diagnostics are explicitly enabled.
    let settings = json!({"settings": {"deslop": {"diagnostics": {"enabled": true}}}});
    write_frame(
        &mut session.stdin,
        &notification("workspace/didChangeConfiguration", &settings)?,
    )?;

    let response = session.call(DIAGNOSTIC, &alpha_document_params(&session)?)?;
    let items = json_array(&response, "/result/items")?;
    assert!(
        !items.is_empty(),
        "the Alpha/Beta clone must publish at least one Deslop diagnostic: {response}"
    );
    let links_to_canonical = items.iter().any(|item| {
        at(item, "source") == "deslop"
            && at_pointer(item, "/relatedInformation/0/location/uri")
                .as_str()
                .is_some_and(|uri| uri.contains("Beta.cs"))
    });
    assert!(
        links_to_canonical,
        "the clone diagnostic must link to the canonical occurrence in Beta.cs so navigation \
         survives without overloading F12: {response}"
    );

    // [FUSED-PAIR-SIGNALS] [CLONE-KIND-LABELS] The diagnostic is a cluster
    // surface: it quotes the `<kind title> × count — mass` contract and
    // renders no pair evidence.
    let deslop_item = items
        .iter()
        .find(|item| at(item, "source") == "deslop")
        .ok_or_else(|| anyhow!("a deslop-sourced diagnostic: {response}"))?;
    let message = json_str(deslop_item, "/message")?;
    assert!(
        message.contains(" × ") && message.contains("code") && message.contains("mass"),
        "the neutral count and mass survive: {message}"
    );
    assert!(
        free_of_pair_signals(message),
        "pair signals must not reach the diagnostic message: {message}"
    );
    Ok(())
}

#[test]
fn additive_code_lens_carries_deslops_own_jump_command_not_definition() -> Result<()> {
    // The additive clone code lens is how Deslop offers occurrence
    // navigation — via its own command, never by overloading F12.
    let mut session = FixtureSession::open(CSHARP_FIXTURE)?;
    wait_for_clusters(&mut session)?;

    let response = session.call(CODE_LENS, &alpha_document_params(&session)?)?;
    let first_lens = json_array(&response, "/result")?.first().ok_or_else(|| {
        anyhow!(
            "Deslop must contribute its additive clone code lens on a duplicated file: {response}"
        )
    })?;
    assert_eq!(
        at_pointer(first_lens, "/command/command"),
        "deslop.jumpToNextOccurrence",
        "the lens must navigate via Deslop's own command, never textDocument/definition: {response}"
    );

    // [FUSED-PAIR-SIGNALS] The lens is a cluster surface: it states the
    // copy count and the jump action, and renders no pair evidence.
    let title = json_str(first_lens, "/command/title")?;
    assert!(
        title.ends_with(" — jump to next"),
        "the jump action stays last: {title}"
    );
    // [LSP-CODE-LENS] The lens names the category and count in plain text.
    // The retired band glyph quantised mass rank into dots; mass is now
    // published as the number it is.
    assert!(
        title.starts_with("Nearly identical code × ") && title.contains(" — mass "),
        "the lens leads with the clone kind and publishes mass: {title}"
    );
    assert!(
        !title.contains('●'),
        "[LSP-CODE-LENS] requires plain text, not a band glyph: {title}"
    );
    assert!(
        !title.contains('`'),
        "a lens title is rendered verbatim — Markdown code spans would show as \
         literal backticks: {title}"
    );
    assert!(
        free_of_pair_signals(title),
        "pair signals must not reach the lens title: {title}"
    );
    Ok(())
}

#[test]
fn refresh_command_re_evaluates_the_corpus_after_an_edit() -> Result<()> {
    // [LSP-COMMANDS] Create the alias before the watcher starts and write
    // outside its root. That usually keeps an automatic pass out of the way,
    // but CI has seen one land first, so the removal is read from the delta
    // across every pass since the edit: whichever ran, it must be reported.
    let workspace = copy_fixture(CSHARP_FIXTURE)?;
    let external = tempfile::tempdir()?;
    let alpha = external.path().join(ALPHA_FILE);
    std::fs::hard_link(workspace.path().join(ALPHA_FILE), &alpha)?;
    let (_guard, mut stdin, mut stdout) = spawn_lsp_guarded(workspace.path())?;
    let _init = handshake(&mut stdin, &mut stdout)?;
    let _report = wait_for_report(&mut stdin, &mut stdout, has_clusters)?;
    let before = call(
        &mut stdin,
        &mut stdout,
        REPORT_DELTA,
        &json!({ "since_generation": 0 }),
    )?;
    let edited_at = json_u64(&before, "/result/to_generation")?;
    std::fs::write(&alpha, SOLO_SOURCE)?;
    let params = json!({ "command": REFRESH_COMMAND });
    let response = call(&mut stdin, &mut stdout, EXECUTE_COMMAND, &params)?;
    assert_refresh_removed_clone(&response, edited_at)?;
    let since_edit = call(
        &mut stdin,
        &mut stdout,
        REPORT_DELTA,
        &json!({ "since_generation": edited_at }),
    )?;
    let removed = json_array(&since_edit, "/result/clusters_removed")?.len();
    assert!(
        removed >= 1,
        "editing Alpha.cs away from Beta.cs must report the clone's removal: {since_edit}"
    );
    let report = call(&mut stdin, &mut stdout, REPORT_GET, &json!({}))?;
    assert_eq!(
        cluster_count(&report),
        NO_CLUSTERS,
        "editing Alpha.cs away from Beta.cs must leave no clone: {report}"
    );
    Ok(())
}

fn assert_refresh_removed_clone(response: &Value, edited_at: u64) -> Result<()> {
    let generation = json_u64(response, "/result/generation")?;
    assert!(
        generation > edited_at,
        "the refresh must publish a newer generation than {edited_at}: {response}"
    );
    assert_eq!(
        json_u64(response, "/result/worstMass")?,
        NO_MASS,
        "nothing duplicated remains to rank: {response}"
    );
    Ok(())
}

/// Extracts a definition target URI from any of the shapes the LSP allows
/// (`Location`, `Location[]`, `LocationLink[]`). Returns `None` when the
/// response carries no usable definition — including a method-not-found
/// error or a null result, both of which mean Deslop declined to answer.
fn definition_location(response: &Value) -> Option<&Value> {
    let result = response.get("result").filter(|value| !value.is_null())?;
    result
        .pointer("/uri")
        .or_else(|| result.pointer("/0/uri"))
        .or_else(|| result.pointer("/0/targetUri"))
}

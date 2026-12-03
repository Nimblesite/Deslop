//! E2E coverage for [LSP-COMMANDS] `workspace/executeCommand`.
//!
//! Drives the real `deslop-lsp` binary over stdio and responds to
//! client-bound `window/showDocument` requests so command handlers run
//! through the same transport a real editor uses.

use anyhow::Result;
use command_cases::{
    assert_advertised_commands, assert_open_cluster_command, assert_open_cluster_invalid_id,
    assert_open_report_command, assert_pick_embedding_model_command,
    assert_refresh_after_edit_notifies_report_changed, assert_refresh_report_command,
    assert_render_html_report_command, assert_report_json_command,
    assert_toggle_incremental_command, assert_unknown_command,
};
use deslop_lsp::commands::{
    OPEN_CLUSTER, OPEN_REPORT, PICK_EMBEDDING_MODEL, REFRESH_REPORT, TOGGLE_INCREMENTAL,
};
use harness::{
    assert_production_model_rows, assert_show_document, call_with_show_document_response, execute,
    in_process_lsp, initialize_in_process, only_show_request,
};
use serde_json::{json, Value};

use crate::common::{at_pointer, copy_fixture, json_array, session::FixtureSession};

#[path = "execute_command/command_cases.rs"]
mod command_cases;
#[path = "execute_command/harness.rs"]
mod harness;

/// The two-file C# workspace these cases are served from.
const CSHARP_FIXTURE: &str = "csharp-small";
const EXECUTE_COMMAND: &str = "workspace/executeCommand";
const COMMAND_FIELD: &str = "command";
const RESULT_COMMAND_POINTER: &str = "/result/command";
const INCREMENTAL_POINTER: &str = "/result/incremental";
const PROVIDER_ID_FIELD: &str = "provider_id";
/// The `csharp-small` file whose deletion retires the fixture's only cluster.
const BETA_FILE: &str = "Beta.cs";
/// Count of clusters the refresh response reports as removed.
const CLUSTERS_REMOVED_POINTER: &str = "/clustersRemoved";
/// Generation the pushed notification advanced to.
const NOTIFIED_GENERATION_POINTER: &str = "/params/generation";
/// Removed-cluster count carried by the pushed notification's summary.
const NOTIFIED_REMOVED_POINTER: &str = "/params/summary/clusters_removed";
const SESSION_CONFIG: &str = "deslop/sessionConfig";
/// Generation the first `refreshReport` publishes after the cold pass.
const REFRESHED_GENERATION: u64 = 2;
/// Cluster-count fields every refresh reply carries.
const REFRESH_COUNTS: [&str; 3] = ["clustersAdded", "clustersRemoved", "clustersUpdated"];

/// Sends `deslop/sessionConfig` and returns the response.
fn session_config(lsp: &mut FixtureSession) -> Result<Value> {
    lsp.call(SESSION_CONFIG, &json!({}))
}

#[test]
fn execute_command_provider_advertises_and_opens_virtual_documents() -> Result<()> {
    let mut lsp = FixtureSession::open(CSHARP_FIXTURE)?;
    assert_advertised_commands(&lsp.init)?;

    let (report_response, report_shows) = call_with_show_document_response(
        &mut lsp.stdin,
        &mut lsp.stdout,
        &json!({ "command": OPEN_REPORT }),
    )?;
    assert_eq!(report_shows.len(), 1, "expected one showDocument request");
    assert_show_document(only_show_request(&report_shows)?, "deslop://report");
    assert_eq!(
        at_pointer(&report_response, "/result/uri"),
        "deslop://report"
    );

    let (cluster_response, cluster_shows) = call_with_show_document_response(
        &mut lsp.stdin,
        &mut lsp.stdout,
        &json!({ "command": OPEN_CLUSTER, "arguments": ["abc123"] }),
    )?;
    assert_eq!(cluster_shows.len(), 1, "expected one cluster document open");
    assert_show_document(
        only_show_request(&cluster_shows)?,
        "deslop://cluster/abc123",
    );
    assert_eq!(
        at_pointer(&cluster_response, RESULT_COMMAND_POINTER),
        OPEN_CLUSTER
    );
    assert_eq!(at_pointer(&cluster_response, "/result/shown"), true);

    drop(lsp);
    Ok(())
}

#[test]
fn execute_command_dispatches_refresh_models_and_incremental_toggle() -> Result<()> {
    let mut lsp = FixtureSession::open(CSHARP_FIXTURE)?;
    assert_eq!(
        at_pointer(&session_config(&mut lsp)?, INCREMENTAL_POINTER),
        true
    );

    let toggled = execute(
        &mut lsp.stdin,
        &mut lsp.stdout,
        &json!({ "command": TOGGLE_INCREMENTAL }),
    )?;
    assert_eq!(
        at_pointer(&toggled, RESULT_COMMAND_POINTER),
        TOGGLE_INCREMENTAL
    );
    assert_eq!(at_pointer(&toggled, INCREMENTAL_POINTER), false);
    assert_eq!(
        at_pointer(&session_config(&mut lsp)?, INCREMENTAL_POINTER),
        false
    );

    let refreshed = execute(
        &mut lsp.stdin,
        &mut lsp.stdout,
        &json!({ "command": REFRESH_REPORT }),
    )?;
    assert_eq!(
        at_pointer(&refreshed, RESULT_COMMAND_POINTER),
        REFRESH_REPORT
    );
    assert_eq!(
        at_pointer(&refreshed, "/result/generation"),
        REFRESHED_GENERATION
    );
    for count in REFRESH_COUNTS {
        assert!(
            refreshed.pointer(&format!("/result/{count}")).is_some(),
            "refresh reply must carry {count}: {refreshed}"
        );
    }

    let models = execute(
        &mut lsp.stdin,
        &mut lsp.stdout,
        &json!({ "command": PICK_EMBEDDING_MODEL }),
    )?;
    assert_eq!(
        at_pointer(&models, RESULT_COMMAND_POINTER),
        PICK_EMBEDDING_MODEL
    );
    assert_production_model_rows(json_array(&models, "/result/models")?);

    drop(lsp);
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn execute_command_handlers_run_in_process_for_coverage() -> Result<()> {
    let workspace = copy_fixture(CSHARP_FIXTURE)?;
    let (mut service, mut socket) = in_process_lsp(workspace.path())?;
    let init = initialize_in_process(&mut service).await?;
    assert_advertised_commands(&init)?;
    assert_open_report_command(&mut service, &mut socket).await?;
    assert_render_html_report_command(&mut service, &mut socket).await?;
    assert_report_json_command(&mut service, &mut socket).await?;
    assert_open_cluster_command(&mut service, &mut socket).await?;
    assert_toggle_incremental_command(&mut service, &mut socket).await?;
    assert_pick_embedding_model_command(&mut service, &mut socket).await?;
    assert_open_cluster_invalid_id(&mut service, &mut socket).await?;
    assert_unknown_command(&mut service, &mut socket).await?;
    assert_refresh_report_command(&mut service, &mut socket).await?;
    assert_refresh_after_edit_notifies_report_changed(&mut service, &mut socket, workspace.path())
        .await?;
    Ok(())
}

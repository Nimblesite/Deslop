//! E2E tests for the state-file and IPC surfaces added by the
//! MCP-architecture fix.
//!
//! [LIVE-STATE-FILE] The LSP writes `.deslop/cache/live-report.json` on
//! initialize and on each cold-pass install — never on incremental passes
//! ([LIVE-SEED-CACHE]) — so the MCP can warm-start without running its own
//! pipeline.
//!
//! [LSP-IPC] The LSP exposes `.deslop/cache/deslop.sock` (Unix only)
//! so the MCP can delegate `duplicates/findSimilar` and
//! `embedding/listModels` without duplicating compute.
//!
//! Whole suite is Unix-gated: it drives the Unix-socket transport
//! end-to-end. The TCP twin that Windows production uses lives in
//! `crates/deslop-mcp/tests/tcp_transport.rs` ([LIVE-IPC-TCP]) and
//! runs on every platform.

#![cfg(unix)]

use std::{fs, path::Path, process::ChildStdin, time::Duration};

use anyhow::{anyhow, ensure, Result};
use common::{
    at, at_pointer, cluster_count, handshake, json_array, spawn_lsp_on_fixture_guarded,
    watched_file_changed, write_frame,
};
use harness::{
    cached_report_bytes, cluster_spans_files, fixture_socket_ready, ipc_command, ipc_request,
    seeded_workspace_ready, socket_path_for, state_file_cluster_count, stdio_report_get,
    wait_for_cluster_count_change, wait_for_file, wait_for_state_file_change,
};

use crate::common::{self, poll::poll_until};

#[path = "state_file_and_ipc/harness.rs"]
mod harness;
#[path = "state_file_and_ipc/pass_kind.rs"]
mod pass_kind;
#[path = "state_file_and_ipc/slow_editor.rs"]
mod slow_editor;

const STATE_FILE: &str = ".deslop/cache/live-report.json";

/// The run-identity key written beside the state file
/// ([LIVE-CACHE-SEED-KEY]). A seed is served as an answer, so the
/// loader refuses a report whose recorded key is absent or does not
/// describe the run asking for it.
const SEED_KEY_FILE: &str = ".deslop/cache/live-report.key";
const ANALYSIS_TIMEOUT: Duration = Duration::from_secs(15);

/// The `Beta.cs` body the incremental tests write to break the
/// `csharp-small` fixture's only clone pair with `Alpha.cs`.
const UNIQUE_BETA_SOURCE: &[u8] =
    b"public class Beta {\n    public string Name() {\n        return \"unique\";\n    }\n}\n";

const CSHARP_FIXTURE: &str = "csharp-small";
/// Id of every single-shot IPC request: the socket serves one per connection.
const IPC_ID: u64 = 1;
/// Sentinel cluster id the synthetic seed carries ([LIVE-CACHE-SEED]).
const SEEDED_CLUSTER_ID: &str = "cached-gh73";
/// `files_analysed` and `cache_stats.hits` the synthetic seed carries.
const SEEDED_FILES_ANALYSED: u64 = 73;
const SEEDED_CACHE_HITS: u64 = 7;
/// Markers of the incompatible persisted state the wipe test stages.
const STALE_TOOL_VERSION: &str = "stale";
const STALE_FILES_ANALYSED: u64 = 999;
/// The `refreshReport` LSP command the IPC endpoint also serves.
const REFRESH_COMMAND: &str = "deslop.lsp.refreshReport";
/// Lowest generation a refresh after the cold pass can publish.
const REFRESH_MIN_GENERATION: u64 = 2;
const NO_CLUSTERS: usize = 0;
/// Count fields every refresh reply exposes.
const REFRESH_COUNT_FIELDS: [&str; 7] = [
    "clustersAdded",
    "clustersRemoved",
    "clustersUpdated",
    "literalFindingsAdded",
    "literalFindingsRemoved",
    "literalFindingsUpdated",
    "worstMass",
];
/// Counts a pure-removal edit must leave at zero.
const UNTOUCHED_COUNT_FIELDS: [&str; 2] = ["clustersAdded", "clustersUpdated"];
/// The only provider a production model listing reports ([REMOVE-STUB]).
const OLLAMA_PROVIDER: &str = "ollama";
/// JSON-RPC method-not-found error code.
const METHOD_NOT_FOUND: i64 = -32601;

/// Breaks the fixture's only clone by rewriting `Beta.cs` in `workspace`
/// and telling the LSP the file changed.
fn break_beta_clone(stdin: &mut ChildStdin, workspace: &Path) -> Result<()> {
    let beta = workspace.join("Beta.cs");
    fs::write(&beta, UNIQUE_BETA_SOURCE)?;
    write_frame(stdin, &watched_file_changed(&beta)?)
}

/// Reads the live report over IPC and requires it to hold clusters.
fn ipc_report_with_clusters(socket_path: &Path) -> Result<(serde_json::Value, usize)> {
    let report = ipc_command(socket_path, IPC_ID, "report/get")?;
    let count = cluster_count(&report);
    ensure!(count > 0, "live IPC report must have clusters: {report}");
    Ok((report, count))
}

/// Asserts the live `reportGet` over stdio holds exactly `expected`
/// clusters; `what` names the view they must agree with.
fn assert_stdio_cluster_count(
    stdin: &mut ChildStdin,
    stdout: &mut std::io::BufReader<std::process::ChildStdout>,
    expected: usize,
    what: &str,
) -> Result<()> {
    let live = stdio_report_get(stdin, stdout)?;
    ensure!(
        cluster_count(&live) == expected,
        "live reportGet must hold the {expected} clusters of {what}: {live}"
    );
    Ok(())
}

/// Asserts `report` is the synthetic seed served verbatim: its sentinel
/// cluster first, with its recorded metadata.
fn assert_served_seed(report: &serde_json::Value) -> Result<()> {
    ensure!(
        at_pointer(report, "/result/clusters/0/id") == SEEDED_CLUSTER_ID,
        "valid cached state must be served before the background scan lands: {report}"
    );
    ensure!(
        at_pointer(report, "/result/files_analysed") == SEEDED_FILES_ANALYSED,
        "valid cached state metadata must be preserved at startup: {report}"
    );
    Ok(())
}

/// Asserts an IPC response carries no JSON-RPC error.
fn assert_ipc_success(response: &serde_json::Value, request: &str) -> Result<()> {
    ensure!(
        response.get("error").is_none(),
        "{request} IPC request must not return a JSON-RPC error: {response}"
    );
    Ok(())
}

/// [LIVE-STATE-FILE] The LSP must write the state file during
/// initialization so the MCP has something to read immediately.
#[test]
fn state_file_exists_after_initialize() -> Result<()> {
    let (workspace, _guard, mut stdin, mut stdout) = spawn_lsp_on_fixture_guarded(CSHARP_FIXTURE)?;
    let _init = handshake(&mut stdin, &mut stdout)?;

    let state_path = workspace.path().join(STATE_FILE);
    wait_for_file(&state_path, ANALYSIS_TIMEOUT)?;

    let bytes = fs::read(&state_path)?;
    let report: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| anyhow!("state file is not valid JSON: {error}"))?;
    ensure!(
        report.get("tool_version").is_some(),
        "state file must contain the current report shape: {report}"
    );
    let count = state_file_cluster_count(&report);
    ensure!(
        count > 0,
        "csharp-small fixture must produce at least one cluster in the state file"
    );

    // Verify the live API cluster count matches the state file content.
    assert_stdio_cluster_count(&mut stdin, &mut stdout, count, "the state file")?;
    Ok(())
}

/// [LIVE-CACHE-SEED] GH #73: when a valid state file already exists,
/// the LSP must answer `reportGet` from that cache instead of blocking
/// startup on a cold full pass.
#[test]
fn issue_73_lsp_report_get_uses_prestaged_live_report_cache() -> Result<()> {
    let (_workspace, _state_path, _guard, mut stdin, mut stdout) =
        seeded_workspace_ready(&cached_report_bytes()?)?;
    let start = std::time::Instant::now();
    let live = stdio_report_get(&mut stdin, &mut stdout)?;
    let elapsed = start.elapsed();

    ensure!(
        elapsed < Duration::from_millis(500),
        "cached startup reportGet must complete under 500ms, took {elapsed:?}"
    );
    ensure!(
        json_array(&live, "/result/clusters")?.len() == 1,
        "cached report must have one cluster: {live}"
    );
    ensure!(
        at_pointer(&live, "/result/clusters/0/id") == SEEDED_CLUSTER_ID,
        "reportGet must return the staged cached cluster before a cold pass: {live}"
    );
    ensure!(
        at_pointer(&live, "/result/files_analysed") == SEEDED_FILES_ANALYSED,
        "reportGet must preserve cached report metadata: {live}"
    );
    ensure!(
        at_pointer(&live, "/result/cache_stats/hits") == SEEDED_CACHE_HITS,
        "reportGet must preserve cached cache stats: {live}"
    );
    Ok(())
}

/// [LIVE-CACHE-SEED], [LIVE-SEED-CACHE], [MCP-IPC-CLIENT] A valid seed
/// cache is a real startup snapshot, not a dead end: the LSP must serve
/// it immediately, then install the background pipeline and keep
/// applying incremental file updates. Under the IPC-truth architecture,
/// freshness is observed via the live `report/get` over IPC — the seed
/// cache is only rewritten on cold-pass install, never on incremental
/// edits.
#[cfg(unix)]
#[test]
fn current_state_file_loads_and_incremental_updates_continue() -> Result<()> {
    let cached_bytes = cached_report_bytes()?;
    let (workspace, state_path, _guard, mut stdin, mut stdout) =
        seeded_workspace_ready(&cached_bytes)?;
    assert_served_seed(&stdio_report_get(&mut stdin, &mut stdout)?)?;

    // Cold-pass install rewrites the seed cache exactly once.
    wait_for_state_file_change(&state_path, &cached_bytes, ANALYSIS_TIMEOUT)?;
    let socket_path = socket_path_for(workspace.path());
    wait_for_file(&socket_path, ANALYSIS_TIMEOUT)?;
    let (post_install, refreshed_count) = ipc_report_with_clusters(&socket_path)?;
    ensure!(
        json_array(&post_install, "/result/clusters")?
            .iter()
            .all(|cluster| at(cluster, "id") != SEEDED_CLUSTER_ID),
        "background full scan must replace the staged cache marker in the live report: {post_install}"
    );

    break_beta_clone(&mut stdin, workspace.path())?;

    let updated_count =
        wait_for_cluster_count_change(&socket_path, refreshed_count, ANALYSIS_TIMEOUT)?;
    ensure!(
        updated_count < refreshed_count,
        "incremental update after cache load must reduce cluster count: {refreshed_count} -> {updated_count}"
    );

    assert_stdio_cluster_count(
        &mut stdin,
        &mut stdout,
        updated_count,
        "the IPC view of the incremental update",
    )?;
    Ok(())
}

/// [LIVE-CACHE-SEED] If the persisted state cannot be loaded as the
/// current report shape, startup must ignore it and write a fresh scan.
#[test]
fn incompatible_state_file_is_wiped_and_startup_scans_from_scratch() -> Result<()> {
    let bad_bytes: &[u8] = br#"{"tool_version":"stale","files_analysed":999,"clusters":[]}"#;
    let (_workspace, state_path, _guard, mut stdin, mut stdout) =
        seeded_workspace_ready(bad_bytes)?;
    wait_for_file(&state_path, ANALYSIS_TIMEOUT)?;

    let fresh_bytes = fs::read(&state_path)?;
    ensure!(
        fresh_bytes != bad_bytes,
        "startup must replace incompatible persisted state"
    );
    let fresh: serde_json::Value = serde_json::from_slice(&fresh_bytes)?;
    ensure!(
        at_pointer(&fresh, "/tool_version") != STALE_TOOL_VERSION,
        "fresh scan must not preserve the incompatible tool marker: {fresh}"
    );
    ensure!(
        at_pointer(&fresh, "/files_analysed") != STALE_FILES_ANALYSED,
        "fresh scan must not preserve incompatible cached metadata: {fresh}"
    );
    ensure!(
        state_file_cluster_count(&fresh) > 0,
        "fresh scan must analyse the workspace and write real clusters: {fresh}"
    );

    assert_stdio_cluster_count(
        &mut stdin,
        &mut stdout,
        state_file_cluster_count(&fresh),
        "the fresh scan written to state",
    )?;
    Ok(())
}

/// [LIVE-SEED-CACHE], [MCP-IPC-CLIENT] After a file edit triggers
/// re-analysis, the live IPC report must reflect the change. Under the
/// IPC-truth architecture the seed cache is not rewritten on every
/// incremental edit; freshness lives in memory and is exposed over the
/// `report/get` IPC method.
#[cfg(unix)]
#[test]
fn state_file_updated_after_file_change() -> Result<()> {
    let (workspace, _guard, mut stdin, _stdout, socket_path) =
        fixture_socket_ready(CSHARP_FIXTURE)?;
    let (_initial, initial_count) = ipc_report_with_clusters(&socket_path)?;

    break_beta_clone(&mut stdin, workspace.path())?;

    let updated_count =
        wait_for_cluster_count_change(&socket_path, initial_count, ANALYSIS_TIMEOUT)?;
    ensure!(
        updated_count < initial_count,
        "removing Beta.cs duplicates must reduce cluster count: \
         {initial_count} → {updated_count}"
    );
    Ok(())
}

/// [LSP-IPC] The LSP must bind the Unix socket and respond to a
/// `duplicates/findSimilar` JSON-RPC request with a valid result.
#[cfg(unix)]
#[test]
fn ipc_socket_handles_find_similar_request() -> Result<()> {
    let (_workspace, _guard, _stdin, _stdout, socket_path) = fixture_socket_ready(CSHARP_FIXTURE)?;

    let response = ipc_request(
        &socket_path,
        IPC_ID,
        "duplicates/findSimilar",
        &serde_json::json!({
            "input": {
                "kind": "snippet",
                "snippet": "namespace N { class C { void M(int x) { return; } } }",
                "language": "csharp"
            },
            "max_results": 5
        }),
    )?;
    assert_ipc_success(&response, "findSimilar")?;
    ensure!(
        response.get("result").is_some(),
        "findSimilar IPC response must contain a result field: {response}"
    );
    Ok(())
}

/// [LSP-IPC] The IPC socket must respond to `embedding/listModels`
/// with a JSON array. Under the stub-removal plan, production lists
/// only the models reachable from the registered providers (Ollama).
/// The array is empty when Ollama is unreachable (CI default) and
/// non-empty otherwise. Every entry, when present, must carry the
/// `provider_id`, `model_id`, and `dimensions` keys the picker reads.
#[cfg(unix)]
#[test]
fn ipc_socket_handles_list_models_request() -> Result<()> {
    let (_workspace, _guard, _stdin, _stdout, socket_path) = fixture_socket_ready(CSHARP_FIXTURE)?;

    let response = ipc_command(&socket_path, IPC_ID, "embedding/listModels")?;
    assert_ipc_success(&response, "listModels")?;
    for entry in json_array(&response, "/result")? {
        ensure!(
            at(entry, "provider_id") == OLLAMA_PROVIDER,
            "every listed model must carry provider_id=ollama (stub removed): {entry}"
        );
        ensure!(
            at(entry, "model_id")
                .as_str()
                .is_some_and(|id| !id.is_empty()),
            "every listed model must carry a non-empty model_id: {entry}"
        );
        ensure!(
            entry.get("dimensions").is_some(),
            "every listed model must expose a dimensions field (may be null until probed): {entry}"
        );
    }
    Ok(())
}

/// [LSP-IPC], [MCP-IPC-CLIENT], [LIVE-RESCAN-FRESHNESS] MCP uses
/// `deslop.lsp.refreshReport` over IPC to force a full re-analysis after
/// an agent edit. The spec's contract is end-state freshness: after the
/// call returns, the live report reflects the on-disk sources and
/// eliminated clusters are gone.
///
/// The assertions are deliberately on the post-refresh state, never on the
/// refresh pass's own delta. The filesystem watcher ingests the external
/// `Beta.cs` write concurrently ([LIVE-SCHEDULER]); whichever pass runs first
/// legitimately carries the removal, so `clustersRemoved` on the refresh
/// response is schedule-dependent — asserting it `>= 1` failed on loaded CI
/// runners whenever the watcher won the race (delta 0/0/0 at generation 3).
/// The end-state pins hold under both schedules, and the watcher half of
/// the contract is pinned by `notifications.rs`.
#[cfg(unix)]
#[test]
fn ipc_socket_handles_refresh_report_request() -> Result<()> {
    let (workspace, _guard, _stdin, _stdout, socket_path) = fixture_socket_ready(CSHARP_FIXTURE)?;

    let (initial, initial_count) = ipc_report_with_clusters(&socket_path)?;
    ensure!(
        cluster_spans_files(&initial, "Alpha.cs", "Beta.cs"),
        "the csharp-small fixture must open with a cluster spanning \
         Alpha.cs and Beta.cs: {initial}"
    );

    fs::write(workspace.path().join("Beta.cs"), UNIQUE_BETA_SOURCE)?;

    let response = ipc_command(&socket_path, IPC_ID, REFRESH_COMMAND)?;
    assert_ipc_success(&response, "refreshReport")?;
    ensure!(
        at_pointer(&response, "/result/command") == REFRESH_COMMAND,
        "refreshReport result must echo the LSP command id: {response}"
    );
    ensure!(
        at_pointer(&response, "/result/generation")
            .as_u64()
            .is_some_and(|generation| generation >= REFRESH_MIN_GENERATION),
        "refreshReport result must advance or expose a live generation: {response}"
    );
    for count_field in REFRESH_COUNT_FIELDS {
        ensure!(
            at_pointer(&response, &format!("/result/{count_field}")).is_u64(),
            "refreshReport must expose {count_field} as a count: {response}"
        );
    }
    // The Beta.cs rewrite only breaks the one clone pair; no schedule can
    // honestly create or reshape a cluster from it.
    for untouched_field in UNTOUCHED_COUNT_FIELDS {
        ensure!(
            at_pointer(&response, &format!("/result/{untouched_field}")) == 0,
            "a pure-removal edit must not report {untouched_field}: {response}"
        );
    }

    // [LIVE-RESCAN-FRESHNESS] After refreshReport returns, the report must
    // reflect disk no matter which pass carried the removal: the fixture's
    // only clone pair is broken, so nothing may remain. A refresh that
    // skipped the rescan would still show the stale Alpha/Beta cluster and
    // fail here.
    let updated = ipc_command(&socket_path, IPC_ID, "report/get")?;
    ensure!(
        cluster_count(&updated) == NO_CLUSTERS,
        "breaking the fixture's only clone pair must empty the live report: \
         {initial_count} -> 0: {updated}"
    );
    Ok(())
}

/// [LSP-IPC] Unrecognised IPC methods must return a JSON-RPC method-not-found
/// error rather than silently dropping the request.
#[cfg(unix)]
#[test]
fn ipc_socket_returns_method_not_found_for_unknown_method() -> Result<()> {
    let (_workspace, _guard, _stdin, _stdout, socket_path) = fixture_socket_ready(CSHARP_FIXTURE)?;

    let response = ipc_command(&socket_path, IPC_ID, "nonexistent/method")?;
    ensure!(
        at_pointer(&response, "/error/code") == METHOD_NOT_FOUND,
        "unknown method must return JSON-RPC {METHOD_NOT_FOUND} method-not-found, got {}: {response}",
        at_pointer(&response, "/error/code")
    );
    Ok(())
}

/// [LIVE-CACHE-SEED] A seeded startup is not a dead end: after serving the
/// synthetic cache instantly, the background cold pass must re-analyse the
/// real corpus and commit, replacing the seed with the genuine report.
/// This drives the deferred-refresh path end-to-end (the prior seed tests
/// only assert the fast cached serve, then exit before the cold pass runs).
#[test]
fn issue_73_cold_pass_commits_and_replaces_the_seed_after_seeded_startup() -> Result<()> {
    let (_workspace, _state_path, _guard, mut stdin, mut stdout) =
        seeded_workspace_ready(&cached_report_bytes()?)?;

    // The first read is served straight from the synthetic seed cache.
    assert_served_seed(&stdio_report_get(&mut stdin, &mut stdout)?)?;

    // Poll until the background cold pass commits the real report — the
    // synthetic `cached-gh73` cluster is replaced by genuine cluster ids.
    let replaced = poll_until(ANALYSIS_TIMEOUT, || {
        let live = stdio_report_get(&mut stdin, &mut stdout).ok()?;
        (at_pointer(&live, "/result/clusters/0/id") != SEEDED_CLUSTER_ID).then_some(())
    });
    ensure!(
        replaced.is_some(),
        "the deferred cold pass must commit the real report, replacing the seed cache"
    );
    Ok(())
}

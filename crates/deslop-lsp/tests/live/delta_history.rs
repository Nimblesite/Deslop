//! [LIVE-DELTA-HISTORY] A long-running live session holds a bounded number
//! of past reports.
//!
//! Every editor edit (`textDocument/didChange`) used to file the outgoing
//! generation's whole `Report` in the `report/delta` history and never
//! release one. On a 3,000-file workspace that is ~11k clusters per
//! generation, so the released v0.45.0 `deslop-lsp` grew past 7 GB over a
//! day of editing. The history is observable over the wire: a delta from a
//! generation the server still holds is a diff (`from_generation` = that
//! generation), a delta from a released one is a restatement
//! (`from_generation` = 0, [LIVE-DELTA]).

use std::{fs, process::ChildStdin, sync::mpsc::Receiver, time::Duration};

use anyhow::{anyhow, ensure, Result};
use deslop_core::live::api::DELTA_HISTORY_GENERATIONS;
use serde_json::Value;

use crate::common::{
    copy_fixture, did_open, json_array_len, json_u64, whole_buffer_change, write_frame,
};
use crate::notifications::{
    recv_method, request_response, spawn_lsp_with_initial_report, FrameResult,
};

const FIXTURE: &str = "csharp-small";
const EDITED_SOURCE: &str = "Beta.cs";
const FIRST_GENERATION: u64 = 1;
const RESTATEMENT_GENERATION: u64 = 0;
/// Edits past the window, so the first generations must have been released.
const EXTRA_EDITS: usize = 3;
/// Edits alternate two bodies; an even count ends on the duplicated original.
const BODY_CYCLE: usize = 2;
const CHANGE_TIMEOUT: Duration = Duration::from_secs(10);
const LANGUAGE: &str = "csharp";
const OPENED_VERSION: i64 = 1;
const CHANGED_METHOD: &str = "deslop/reportChanged";
const DELTA_METHOD: &str = "deslop/reportDelta";
const REPORT_GET_METHOD: &str = "deslop/reportGet";
const NOTIFIED_GENERATION: &str = "/params/generation";
const DELTA_FROM: &str = "/result/from_generation";
const DELTA_TO: &str = "/result/to_generation";
const DELTA_ADDED: &str = "/result/clusters_added";
const DELTA_REMOVED: &str = "/result/clusters_removed";
const REPORT_CLUSTERS: &str = "/result/clusters";
const SINCE_GENERATION: &str = "since_generation";
const NO_CLUSTERS: usize = 0;
/// Breaks the fixture's clone, so each save flips the cluster set.
const UNIQUE_BODY: &str =
    "public class Beta {\n    public string Name() {\n        return \"unique\";\n    }\n}\n";

/// A running server's stdin and the channel its frames arrive on.
type Client<'a> = (&'a mut ChildStdin, &'a Receiver<FrameResult>);

/// Many edits in one session: generations older than the window restate
/// the live report exactly, the oldest one still held and every newer one
/// diff, and each edit advances the generation by exactly one.
#[test]
fn live_session_releases_reports_older_than_the_delta_history_window() -> Result<()> {
    let workspace = copy_fixture(FIXTURE)?;
    let edited = workspace.path().join(EDITED_SOURCE);
    let original = fs::read_to_string(&edited)?;
    let uri = deslop_lsp::backend::path_to_uri(&edited)
        .ok_or_else(|| anyhow!("path is not absolute: {}", edited.display()))?;
    let (_guard, mut stdin, frames, _initial) = spawn_lsp_with_initial_report(workspace.path())?;
    write_frame(
        &mut stdin,
        &did_open(uri.as_str(), LANGUAGE, OPENED_VERSION, &original)?,
    )?;

    let bodies = [UNIQUE_BODY, original.as_str()];
    let edits = (DELTA_HISTORY_GENERATIONS + EXTRA_EDITS).next_multiple_of(BODY_CYCLE);
    let mut latest = FIRST_GENERATION;
    for (version, body) in (OPENED_VERSION + 1..).zip(bodies.iter().cycle().take(edits)) {
        write_frame(
            &mut stdin,
            &whole_buffer_change(uri.as_str(), version, body)?,
        )?;
        latest = generation_after(&frames, latest)?;
    }
    ensure!(
        latest == FIRST_GENERATION + u64::try_from(edits)?,
        "each of the {edits} edits must publish exactly one generation, ending on {latest}"
    );

    let oldest_held = latest - u64::try_from(DELTA_HISTORY_GENERATIONS)?;
    ensure!(
        oldest_held > FIRST_GENERATION,
        "the session must run past the window so at least one generation is released"
    );
    let mut client: Client<'_> = (&mut stdin, &frames);
    for since in oldest_held..latest {
        let _diff = expect_delta(&mut client, since, since, latest)?;
    }
    for since in FIRST_GENERATION..oldest_held {
        expect_restatement(&mut client, since, latest)?;
    }
    Ok(())
}

/// A delta from released generation `since` restates exactly the live
/// report: every live cluster added, nothing removed.
fn expect_restatement(client: &mut Client<'_>, since: u64, latest: u64) -> Result<()> {
    let restated = expect_delta(client, since, RESTATEMENT_GENERATION, latest)?;
    let live = request_response(
        client.0,
        client.1,
        REPORT_GET_METHOD,
        &serde_json::json!({}),
    )?;
    let live_clusters = json_array_len(&live, REPORT_CLUSTERS)?;
    ensure!(
        live_clusters > NO_CLUSTERS
            && json_array_len(&restated, DELTA_ADDED)? == live_clusters
            && json_array_len(&restated, DELTA_REMOVED)? == NO_CLUSTERS,
        "a restatement from {since} lists exactly the {live_clusters} live clusters and \
         removes none: {restated}"
    );
    Ok(())
}

/// Requests a delta from `since` and checks it runs `from` -> `latest`.
fn expect_delta(client: &mut Client<'_>, since: u64, from: u64, latest: u64) -> Result<Value> {
    let params = serde_json::json!({ SINCE_GENERATION: since });
    let delta = request_response(client.0, client.1, DELTA_METHOD, &params)?;
    ensure!(
        json_u64(&delta, DELTA_FROM)? == from && json_u64(&delta, DELTA_TO)? == latest,
        "with a {DELTA_HISTORY_GENERATIONS}-generation history and current generation \
         {latest}, a delta from {since} must run {from} -> {latest}: {delta}"
    );
    Ok(delta)
}

/// Waits for the first `reportChanged` announcing a generation newer than
/// `announced`; buffer acknowledgements (the `didOpen` included) re-announce
/// the current one.
fn generation_after(frames: &Receiver<FrameResult>, announced: u64) -> Result<u64> {
    loop {
        let changed = recv_method(frames, CHANGED_METHOD, CHANGE_TIMEOUT)?;
        let generation = json_u64(&changed, NOTIFIED_GENERATION)?;
        if generation > announced {
            return Ok(generation);
        }
    }
}

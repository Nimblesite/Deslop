//! [LIVE-DELTA-HISTORY] A long-running live session holds a bounded number
//! of past reports.
//!
//! Every editor edit (`textDocument/didChange`) used to file the outgoing generation's whole `Report` in
//! the `report/delta` history and never release one. On a 3,000-file
//! workspace that is ~11k clusters per generation, so the released v0.45.0
//! `deslop-lsp` grew past 7 GB over a day of editing. The history is
//! observable over the wire: a delta from a generation the server still
//! holds is a diff (`from_generation` = that generation), a delta from a
//! released one is a restatement (`from_generation` = 0, [LIVE-DELTA]).

use std::{fs, sync::mpsc::Receiver, time::Duration};

use anyhow::{anyhow, ensure, Result};
use deslop_core::live::api::DELTA_HISTORY_GENERATIONS;
use serde_json::Value;

use crate::common::{notification, whole_buffer_change, write_frame};
use crate::notifications::{
    recv_method, request_response, spawn_lsp_with_initial_report, FrameResult,
};

const FIXTURE: &str = "csharp-small";
const EDITED_SOURCE: &str = "Beta.cs";
const FIRST_GENERATION: u64 = 1;
const RESTATEMENT_GENERATION: u64 = 0;
const ONE_GENERATION: u64 = 1;
/// Edits past the window. Even, so the session ends on the duplicated
/// original and the restatement has clusters to list.
const EXTRA_EDITS: usize = 4;
const CHANGE_TIMEOUT: Duration = Duration::from_secs(10);
const DID_OPEN: &str = "textDocument/didOpen";
const LANGUAGE: &str = "csharp";
const OPENED_VERSION: i64 = 1;
const CHANGED_METHOD: &str = "deslop/reportChanged";
const DELTA_METHOD: &str = "deslop/reportDelta";
/// Breaks the fixture's clone, so each save flips the cluster set.
const UNIQUE_BODY: &str =
    "public class Beta {\n    public string Name() {\n        return \"unique\";\n    }\n}\n";

/// Many edits in one session: the oldest generations are released, the
/// recent window still diffs, and the current generation keeps advancing.
#[test]
fn live_session_releases_reports_older_than_the_delta_history_window() -> Result<()> {
    let workspace = crate::common::copy_fixture(FIXTURE)?;
    let edited = workspace.path().join(EDITED_SOURCE);
    let original = fs::read_to_string(&edited)?;
    let uri = deslop_lsp::backend::path_to_uri(&edited)
        .ok_or_else(|| anyhow!("path is not absolute: {}", edited.display()))?;
    let (_guard, mut stdin, frames, _initial) = spawn_lsp_with_initial_report(workspace.path())?;
    write_frame(&mut stdin, &did_open(uri.as_str(), &original)?)?;

    let bodies = [UNIQUE_BODY, original.as_str()];
    let edits = DELTA_HISTORY_GENERATIONS + EXTRA_EDITS;
    let mut generations = Vec::with_capacity(edits);
    let mut announced = FIRST_GENERATION;
    for (version, body) in (OPENED_VERSION + 1..).zip(bodies.iter().cycle().take(edits)) {
        write_frame(
            &mut stdin,
            &whole_buffer_change(uri.as_str(), version, body)?,
        )?;
        announced = generation_after(&frames, announced)?;
        generations.push(announced);
    }
    let latest = *generations.last().ok_or_else(|| anyhow!("no edits ran"))?;
    ensure!(
        latest == FIRST_GENERATION + u64::try_from(edits)?,
        "each of the {edits} edits must publish exactly one generation: {generations:?}"
    );

    let oldest = delta_from(&mut stdin, &frames, FIRST_GENERATION)?;
    ensure!(
        from_generation(&oldest)? == RESTATEMENT_GENERATION,
        "generation {FIRST_GENERATION} is {} edits behind the current {latest}; its report \
         must be released (delta restates from 0), but the server still diffs against it: {oldest}",
        generations.len()
    );
    ensure!(
        generation(&oldest)? == latest,
        "a restatement must carry the current generation {latest}: {oldest}"
    );
    ensure!(
        clusters_added(&oldest)? > 0,
        "a restatement lists every live cluster: {oldest}"
    );

    let recent = latest - ONE_GENERATION;
    let windowed = delta_from(&mut stdin, &frames, recent)?;
    ensure!(
        from_generation(&windowed)? == recent,
        "the previous generation {recent} is inside the history window and must still diff: \
         {windowed}"
    );
    ensure!(
        generation(&windowed)? == latest,
        "a windowed delta must land on the current generation {latest}: {windowed}"
    );
    Ok(())
}

/// Waits for the first `reportChanged` announcing a generation newer than
/// `announced`; buffer acknowledgements (the `didOpen` included) re-announce
/// the current one.
fn generation_after(frames: &Receiver<FrameResult>, announced: u64) -> Result<u64> {
    loop {
        let changed = recv_method(frames, CHANGED_METHOD, CHANGE_TIMEOUT)?;
        let generation = field(&changed, "/params/generation")?;
        if generation > announced {
            return Ok(generation);
        }
    }
}

fn did_open(uri: &str, text: &str) -> Result<String> {
    notification(
        DID_OPEN,
        &serde_json::json!({
            "textDocument": {
                "uri": uri, "languageId": LANGUAGE, "version": OPENED_VERSION, "text": text
            }
        }),
    )
}

fn delta_from(
    stdin: &mut std::process::ChildStdin,
    frames: &Receiver<FrameResult>,
    since: u64,
) -> Result<Value> {
    let params = serde_json::json!({ "since_generation": since });
    request_response(stdin, frames, DELTA_METHOD, &params)
}

fn from_generation(delta: &Value) -> Result<u64> {
    field(delta, "/result/from_generation")
}

fn generation(delta: &Value) -> Result<u64> {
    field(delta, "/result/to_generation")
}

fn clusters_added(delta: &Value) -> Result<usize> {
    delta
        .pointer("/result/clusters_added")
        .and_then(Value::as_array)
        .map(Vec::len)
        .ok_or_else(|| anyhow!("missing clusters_added: {delta}"))
}

fn field(frame: &Value, pointer: &str) -> Result<u64> {
    frame
        .pointer(pointer)
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow!("missing numeric field {pointer}: {frame}"))
}

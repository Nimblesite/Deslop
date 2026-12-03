//! [LIVE-SCHEDULER-HEAP-STEADY] [TEST-MEMORY-BINARY] [LSPKIT-ADOPT-LEAKS]
//! End-to-end heap-steadiness test for `deslop-lsp` running on `lspkit-server`.
//!
//! Drives a real [`deslop_lsp::server::Session`] through LSP requests and
//! notifications (`initialize`, `didOpen`, `didChange`, `didClose`,
//! `didChangeWatchedFiles`, `deslop/reportGet`, `deslop/reportDelta`,
//! `textDocument/diagnostic`, `textDocument/codeLens`) plus a mid-corpus burst
//! of files that enter and leave the workspace. After every round the workspace
//! returns to its exact baseline bytes, so any heap growth is a leak.

mod churn;
mod ipc_subscribers;
#[path = "../common/poll.rs"]
mod poll;

use std::{
    fs,
    path::Path,
    sync::{Mutex, PoisonError},
};

use anyhow::{anyhow, Context, Result};
use deslop_core::live::transport::IpcMode;
use deslop_lsp::{
    backend::{path_to_uri, LspBackend, LspEmbeddingConfig},
    server::{connect, Session},
};
use lspkit_server::{Message, RequestId};
use peak_alloc::PeakAlloc;
use serde_json::{json, Value};

/// Counts every live heap byte across `deslop-lsp`, `deslop-core`, and `lspkit-server`.
#[global_allocator]
static ALLOCATOR: PeakAlloc = PeakAlloc;

/// The allocator counts the whole process, so its tests take turns.
static MEASURING: Mutex<()> = Mutex::new(());

/// Resident duplicate files so the report holds a real cluster.
const RESIDENT_FILES: [&str; 3] = ["Ledger.cs", "Journal.cs", "Statement.cs"];
/// File edited through LSP open-buffer notifications.
const EDITED_FILE: &str = "Ledger.cs";
/// Prefix of burst files that sort before every resident file.
const LEADING_BURST_PREFIX: &str = "AlphaBurst";
/// Number of leading burst files added and removed per burst.
const LEADING_BURST_FILES: usize = 24;
/// Minimum subtree size for the test workspace.
const MIN_NODES: u32 = 15;
/// Warm-up rounds before taking the heap baseline.
const WARM_ROUNDS: u32 = 4;
/// Measured rounds whose retained heap growth must stay bounded.
const MEASURED_ROUNDS: u32 = 8;
/// Maximum permitted live heap growth after returning to the baseline workspace.
const MAX_GROWTH_BYTES: usize = 16_384;
/// Baseline method body shared across duplicate classes.
const SETTLED: &str = "total = total + amount * 2;";
/// Edited method body applied during a round.
const EDITED: &str = "total = total - amount * 3;";

/// A class named after its file whose loop holds `body`.
fn class_source(stem: &str, body: &str) -> String {
    format!(
        "namespace Books\n{{\n    public class {stem}\n    {{\n        public int Settle(int[] amounts)\n        {{\n            var total = 0;\n            foreach (var amount in amounts)\n            {{\n                {body}\n                if (total > 1000)\n                {{\n                    total = total / 2;\n                }}\n            }}\n            return total;\n        }}\n    }}\n}}\n"
    )
}

/// Writes `name` holding `body`.
fn write_class(root: &Path, name: &str, body: &str) -> Result<()> {
    let stem = name.trim_end_matches(".cs");
    fs::write(root.join(name), class_source(stem, body)).with_context(|| format!("write {name}"))
}

/// Converts a path to an LSP URI string.
fn uri_string(path: &Path) -> Result<String> {
    path_to_uri(path)
        .map(|uri| uri.as_str().to_owned())
        .ok_or_else(|| anyhow!("cannot build URI for {}", path.display()))
}

/// Sends one LSP request and asserts it succeeded.
async fn request(session: &Session, id: i64, method: &str, params: Value) -> Result<Value> {
    let reply = session
        .call(Message::request(RequestId::Number(id), method, params))
        .await
        .ok_or_else(|| anyhow!("{method} returned no reply"))?;
    if let Some(error) = reply.error {
        return Err(anyhow!("{method} failed: {}", error.message));
    }
    Ok(reply.result.unwrap_or(Value::Null))
}

/// Sends one LSP notification.
async fn notify(session: &Session, method: &str, params: Value) {
    let _none = session.call(Message::notification(method, params)).await;
}

/// Runs one normal LSP edit + query round (without a leading burst).
async fn edit_round(session: &Session, root: &Path, next_id: &mut i64) -> Result<()> {
    let edited_path = root.join(EDITED_FILE);
    let edited_uri = uri_string(&edited_path)?;

    notify(
        session,
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": edited_uri,
                "languageId": "csharp",
                "version": 1,
                "text": class_source("Ledger", EDITED),
            }
        }),
    )
    .await;

    notify(
        session,
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": edited_uri, "version": 2 },
            "contentChanges": [{ "text": class_source("Ledger", SETTLED) }]
        }),
    )
    .await;

    notify(
        session,
        "textDocument/didClose",
        json!({ "textDocument": { "uri": edited_uri } }),
    )
    .await;

    for (method, params) in [
        ("deslop/reportGet", json!({})),
        ("deslop/reportDelta", json!({ "sinceGeneration": 1 })),
        (
            "textDocument/diagnostic",
            json!({ "textDocument": { "uri": edited_uri } }),
        ),
        (
            "textDocument/codeLens",
            json!({ "textDocument": { "uri": edited_uri } }),
        ),
    ] {
        *next_id = next_id.saturating_add(1);
        let _value = request(session, *next_id, method, params).await?;
    }
    Ok(())
}

/// Adds and deletes a burst of leading-sort-order files through `didChangeWatchedFiles`.
async fn burst_round(session: &Session, root: &Path) -> Result<()> {
    let mut changes = Vec::with_capacity(LEADING_BURST_FILES);
    for index in 0..LEADING_BURST_FILES {
        let name = format!("{LEADING_BURST_PREFIX}{index:02}.cs");
        write_class(root, &name, SETTLED)?;
        changes.push(json!({ "uri": uri_string(&root.join(&name))?, "type": 1 }));
    }
    notify(
        session,
        "workspace/didChangeWatchedFiles",
        json!({ "changes": changes }),
    )
    .await;

    let mut deletions = Vec::with_capacity(LEADING_BURST_FILES);
    for index in 0..LEADING_BURST_FILES {
        let name = format!("{LEADING_BURST_PREFIX}{index:02}.cs");
        let path = root.join(&name);
        fs::remove_file(&path).context("delete burst file")?;
        deletions.push(json!({ "uri": uri_string(&path)?, "type": 3 }));
    }
    notify(
        session,
        "workspace/didChangeWatchedFiles",
        json!({ "changes": deletions }),
    )
    .await;
    Ok(())
}

#[test]
fn lsp_session_returns_heap_to_baseline_after_edits_and_bursts() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("build tokio runtime")?;

    runtime.block_on(async {
        let workspace = tempfile::tempdir().context("tempdir")?;
        let root = workspace.path();
        for name in RESIDENT_FILES {
            write_class(root, name, SETTLED)?;
        }
        let embedding = LspEmbeddingConfig::default();
        let (session, mut socket) = connect(|client| {
            LspBackend::new_with_config(
                client,
                root.to_path_buf(),
                MIN_NODES,
                &embedding,
                IpcMode::platform_default(),
            )
        })
        .context("connect lsp session")?;

        let drain = tokio::spawn(async move {
            while socket.next().await.is_some() {}
        });

        let mut next_id = 1_i64;
        let _init = request(
            &session,
            next_id,
            "initialize",
            json!({ "capabilities": {} }),
        )
        .await?;
        notify(&session, "initialized", json!({})).await;

        for _ in 0..WARM_ROUNDS {
            edit_round(&session, root, &mut next_id).await?;
        }
        let warm_heap = ALLOCATOR.current_usage();

        for _ in 0..MEASURED_ROUNDS {
            edit_round(&session, root, &mut next_id).await?;
            burst_round(&session, root).await?;
        }
        // Flush the 8-generation delta-history window ([LIVE-DELTA-HISTORY])
        // with baseline edits so burst snapshots leave `previous_reports`.
        for _ in 0..WARM_ROUNDS {
            edit_round(&session, root, &mut next_id).await?;
        }
        let grown = ALLOCATOR.current_usage().saturating_sub(warm_heap);
        drain.abort();
        assert!(
            grown <= MAX_GROWTH_BYTES,
            "{MEASURED_ROUNDS} LSP edit+burst rounds left {grown} more heap bytes held (from {warm_heap}): past the {MAX_GROWTH_BYTES}-byte bound"
        );
        Ok(())
    })
}

//! The `textDocument/*` notifications a real editor sends.

use anyhow::Result;

use super::notification;

/// The `textDocument/didOpen` VS Code sends for `uri` holding `text`.
pub fn did_open(uri: &str, language: &str, version: i64, text: &str) -> Result<String> {
    const DID_OPEN: &str = "textDocument/didOpen";
    notification(
        DID_OPEN,
        &serde_json::json!({
            "textDocument": { "uri": uri, "languageId": language, "version": version, "text": text }
        }),
    )
}

/// A whole-buffer `textDocument/didChange`: the buffer at `uri` becomes
/// `text` at editor `version`.
pub fn whole_buffer_change(uri: &str, version: i64, text: &str) -> Result<String> {
    const DID_CHANGE: &str = "textDocument/didChange";
    notification(
        DID_CHANGE,
        &serde_json::json!({
            "textDocument": { "uri": uri, "version": version },
            "contentChanges": [{ "text": text }]
        }),
    )
}

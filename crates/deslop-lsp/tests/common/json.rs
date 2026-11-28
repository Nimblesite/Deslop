//! Required-field readers for JSON-RPC frames.

use anyhow::{anyhow, Result};
use serde_json::Value;

/// Reads a required integer field from a JSON frame.
pub fn json_u64(frame: &Value, pointer: &str) -> Result<u64> {
    frame
        .pointer(pointer)
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow!("missing numeric field {pointer}: {frame}"))
}

/// Reads a required array length from a JSON frame.
pub fn json_array_len(frame: &Value, pointer: &str) -> Result<usize> {
    frame
        .pointer(pointer)
        .and_then(Value::as_array)
        .map(Vec::len)
        .ok_or_else(|| anyhow!("missing array field {pointer}: {frame}"))
}

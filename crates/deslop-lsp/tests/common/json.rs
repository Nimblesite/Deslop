//! Required-field readers for JSON-RPC frames.

use anyhow::{anyhow, Result};
use serde_json::Value;

/// Reads the value at `pointer` through `read`, naming the `kind` of field
/// and the frame when it is absent or of another type.
fn required<'a, T>(
    frame: &'a Value,
    pointer: &str,
    kind: &str,
    read: impl FnOnce(&'a Value) -> Option<T>,
) -> Result<T> {
    frame
        .pointer(pointer)
        .and_then(read)
        .ok_or_else(|| anyhow!("missing {kind} field {pointer}: {frame}"))
}

/// Reads a required integer field from a JSON frame.
pub fn json_u64(frame: &Value, pointer: &str) -> Result<u64> {
    required(frame, pointer, "numeric", Value::as_u64)
}

/// Reads a required array field from a JSON frame.
pub fn json_array<'a>(frame: &'a Value, pointer: &str) -> Result<&'a Vec<Value>> {
    required(frame, pointer, "array", Value::as_array)
}

/// Reads a required array length from a JSON frame.
pub fn json_array_len(frame: &Value, pointer: &str) -> Result<usize> {
    Ok(json_array(frame, pointer)?.len())
}

/// Reads a required string field from a JSON frame.
pub fn json_str<'a>(frame: &'a Value, pointer: &str) -> Result<&'a str> {
    required(frame, pointer, "string", Value::as_str)
}

/// Reads a required floating-point field from a JSON frame.
pub fn json_f64(frame: &Value, pointer: &str) -> Result<f64> {
    required(frame, pointer, "numeric", Value::as_f64)
}

/// Resolves `pointer` to the value it names, or `Null` when the path is
/// absent, so an `assert_eq!` against a missing field fails loudly (the
/// same contract [`super::at`] gives a single key).
pub fn at_pointer<'a>(value: &'a Value, pointer: &str) -> &'a Value {
    value.pointer(pointer).unwrap_or(&Value::Null)
}

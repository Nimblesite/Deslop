//! LSP position conversion shared by client-side workspace-edit tests.

use anyhow::{Context, Result};
use serde_json::Value;

/// Converts an LSP `{line, character}` position to a byte offset in an
/// ASCII source buffer.
///
/// # Errors
///
/// Returns an error when a coordinate is absent, invalid, or out of range.
pub fn byte_offset(source: &str, position: &Value) -> Result<usize> {
    let line = position
        .get("line")
        .and_then(Value::as_u64)
        .context("position line")?;
    let character = position
        .get("character")
        .and_then(Value::as_u64)
        .context("position character")?;
    let line_start = source
        .split_inclusive('\n')
        .scan(0_usize, |offset, text| {
            let start = *offset;
            *offset = offset.saturating_add(text.len());
            Some(start)
        })
        .nth(usize::try_from(line).context("line fits")?)
        .context("line exists")?;
    Ok(line_start.saturating_add(usize::try_from(character).context("char fits")?))
}

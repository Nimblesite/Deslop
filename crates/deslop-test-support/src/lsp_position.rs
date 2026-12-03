//! LSP position conversion and text edits shared by client-side
//! workspace-edit tests.

use std::cmp::Reverse;

use anyhow::{ensure, Context, Result};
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

/// Applies LSP `TextEdit`s to an ASCII source buffer in descending start
/// order, mirroring the editor's atomic `workspace/applyEdit`.
///
/// # Errors
///
/// Returns an error when an edit lacks a range or its text, or lies out of
/// bounds.
pub fn apply_text_edits(source: &str, edits: &[Value]) -> Result<String> {
    ensure!(source.is_ascii(), "fixture must stay ASCII for offset math");
    let mut spans: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|entry| {
            let range = entry.get("range").context("edit range")?;
            let start = byte_offset(source, range.get("start").context("range start")?)?;
            let end = byte_offset(source, range.get("end").context("range end")?)?;
            let text = entry
                .get("newText")
                .and_then(Value::as_str)
                .context("edit newText")?;
            Ok((start, end, text))
        })
        .collect::<Result<_>>()?;
    spans.sort_by_key(|span| Reverse(span.0));
    let mut buffer = source.to_owned();
    for (start, end, text) in spans {
        ensure!(start <= end && end <= buffer.len(), "edit range in bounds");
        buffer.replace_range(start..end, text);
    }
    Ok(buffer)
}

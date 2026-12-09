//! Shared occurrence display locations for rendered reports and live editor surfaces.

/// Badge text for an occurrence's diff membership
/// ([OUTPUT-SCHEMA-DIFF-TAGS]). `[in diff]` marks an occurrence whose
/// lines the verified diff added; `[existing]` marks one that predates
/// it. `None` on a run without `--diff`, so every no-diff surface
/// stays byte-identical. The one shared badge source — text, HTML,
/// and any future surface must call this, never restate the strings.
#[must_use]
pub fn diff_badge(in_diff: Option<bool>) -> Option<&'static str> {
    in_diff.map(|added| if added { "[in diff]" } else { "[existing]" })
}

/// Counts newline bytes in `bytes`.
pub(crate) fn count_newlines(bytes: &[u8]) -> u64 {
    let mut count = 0_u64;
    for byte in bytes {
        if *byte == b'\n' {
            count = count.saturating_add(1);
        }
    }
    count
}

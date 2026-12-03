//! Shared black-box plumbing for live edit equivalence and cost suites.

use std::{fs, path::Path};

use anyhow::{Context, Result};
use deslop_core::{live::AnalysisSession, report::Report};
use serde_json::Value;

use super::{CaptureSubscriber, CapturedEvents};

/// The report field that records cache reuse, the one permitted difference
/// between a live and a cold report.
const CACHE_STATS_FIELD: &str = "cache_stats";

/// Runs `pass` under a capturing subscriber and returns its value and events.
pub(crate) fn observed<T>(pass: impl FnOnce() -> Result<T>) -> Result<(T, CapturedEvents)> {
    let captured = CapturedEvents::default();
    let subscriber = CaptureSubscriber::new(captured.clone());
    let value = tracing::subscriber::with_default(subscriber, pass)?;
    Ok((value, captured))
}

/// Asserts that `files` remain together in one whole reported cluster.
pub(crate) fn assert_clustered_files(report: &Report, files: &[&str], when: &str) {
    let family = report.clusters.iter().find(|cluster| {
        files.iter().all(|name| {
            cluster
                .occurrences
                .iter()
                .any(|occurrence| occurrence.path.ends_with(name))
        })
    });
    assert_eq!(
        family.map(|cluster| cluster.occurrences.len()),
        Some(files.len()),
        "{when}: {files:?} stay one whole cluster"
    );
}

/// Saves `source` to `file` and feeds that path through one live pass.
pub(crate) fn save_edit(
    session: &mut AnalysisSession,
    root: &Path,
    file: &str,
    source: &str,
    round: u8,
) -> Result<()> {
    let path = root.join(file);
    fs::write(&path, source).with_context(|| format!("save round {round}"))?;
    session
        .apply_changes(&[path])
        .map(drop)
        .context("apply edit")
}

/// Saves round `round` of `file`, as `source` spells it, and feeds that
/// path through one live pass — the edit every cost suite makes between
/// readings.
pub(crate) fn save_round(
    session: &mut AnalysisSession,
    root: &Path,
    file: &str,
    source: impl Fn(u8) -> String,
    round: u8,
) -> Result<()> {
    save_edit(session, root, file, &source(round), round)
}

/// A workspace holding only `source` in `file`: what one file costs from
/// cold, for comparison with an edit to it inside a larger workspace.
pub(crate) fn lone_file_workspace(file: &str, source: &str) -> Result<tempfile::TempDir> {
    let alone = tempfile::tempdir().context("tempdir")?;
    fs::write(alone.path().join(file), source).context("write lone file")?;
    Ok(alone)
}

/// Serialises a report for live/cold comparison without its cache-reuse record.
pub(crate) fn comparable(report: &Report) -> Result<Value> {
    let mut value = serde_json::to_value(report).context("serialise report")?;
    if let Some(fields) = value.as_object_mut() {
        drop(fields.remove(CACHE_STATS_FIELD));
    }
    Ok(value)
}

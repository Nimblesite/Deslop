//! Shared black-box plumbing for live edit equivalence and cost suites.

use std::{collections::BTreeMap, fs, path::Path};

use anyhow::{anyhow, Context, Result};
use deslop_core::{
    live::AnalysisSession,
    report::{Report, ReportCluster},
};
use serde_json::Value;

use super::{live_session, CaptureSubscriber, CapturedEvents};

/// The report field that records cache reuse, the one permitted difference
/// between a live and a cold report.
const CACHE_STATS_FIELD: &str = "cache_stats";
/// Tracing message emitted at the end of every pipeline stage.
pub(crate) const STAGE_MESSAGE: &str = "cluster stage complete";

/// Parses one numeric field from a captured tracing event's key/value map.
pub(crate) fn parse_u64_field(values: &BTreeMap<String, String>, name: &str) -> Result<u64> {
    values
        .get(name)
        .ok_or_else(|| anyhow!("record has no {name}: {values:?}"))?
        .parse()
        .with_context(|| format!("{name} is not a count"))
}

/// Reads the last `input` count logged by `stage` in `captured`.
pub(crate) fn stage_input(captured: &CapturedEvents, stage: &str) -> Result<u64> {
    let event = captured
        .events(STAGE_MESSAGE)?
        .into_iter()
        .rfind(|entry| entry.values.get("stage").map(String::as_str) == Some(stage))
        .ok_or_else(|| anyhow!("no {stage} record: {:?}", captured.all()))?;
    parse_u64_field(&event.values, "input")
}

/// Runs `pass` under a capturing subscriber and returns its value and events.
pub(crate) fn observed<T>(pass: impl FnOnce() -> Result<T>) -> Result<(T, CapturedEvents)> {
    let captured = CapturedEvents::default();
    let subscriber = CaptureSubscriber::new(captured.clone());
    let value = tracing::subscriber::with_default(subscriber, pass)?;
    Ok((value, captured))
}

/// Runs `pass` under a capturing subscriber and extracts a metric via `read`.
pub(crate) fn observed_with<T, M>(
    pass: impl FnOnce() -> Result<T>,
    read: impl FnOnce(&CapturedEvents) -> Result<M>,
) -> Result<(T, M)> {
    let (value, captured) = observed(pass)?;
    Ok((value, read(&captured)?))
}

/// Measures `read` on a cold workspace holding only `source` in `file`.
pub(crate) fn lone_file_cost<M>(
    file: &str,
    source: &str,
    read: impl FnOnce(&CapturedEvents) -> Result<M>,
) -> Result<M> {
    let alone = lone_file_workspace(file, source)?;
    observed_with(|| live_session(alone.path()), read).map(|(_, metric)| metric)
}

/// Whether `cluster` has an occurrence in each of `files`.
pub(crate) fn touches_every_file(cluster: &ReportCluster, files: &[&str]) -> bool {
    files.iter().all(|name| {
        cluster
            .occurrences
            .iter()
            .any(|occurrence| occurrence.path.ends_with(name))
    })
}

/// Asserts that `files` remain together in one whole reported cluster.
pub(crate) fn assert_clustered_files(report: &Report, files: &[&str], when: &str) {
    let family = report
        .clusters
        .iter()
        .find(|cluster| touches_every_file(cluster, files));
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

/// The file the edit-cost suites edit; it shares no structure with [`COPY_FILES`] or the fixtures' clone pairs.
pub(crate) const EDITED_FILE: &str = "Inventory.cs";
/// Three files holding one method byte for byte: the pairing star joins each copy to the first, so recovery must weld the other two.
pub(crate) const COPY_FILES: [&str; 3] = ["Ledger.cs", "Journal.cs", "Register.cs"];
/// Successive saves of the edited file, each a structural change.
pub(crate) const EDIT_ROUNDS: u8 = 3;
/// One more statement per round.
const EXTRA_STATEMENT: &str = "            stock[name] = stock.Count;\n";

/// A stock class unrelated to the copies and fixtures; `round` adds statements so every save changes structure.
pub(crate) fn inventory_source(round: u8) -> String {
    let extra = EXTRA_STATEMENT.repeat(usize::from(round));
    format!(
        "using System.Collections.Generic;\n\nnamespace Stores\n{{\n    public class Inventory\n    {{\n        private readonly Dictionary<string, int> stock = new Dictionary<string, int>();\n\n        public int Restock(string name, int amount)\n        {{\n{extra}            stock.TryGetValue(name, out var held);\n            stock[name] = held + amount * 2;\n            return stock[name] - held;\n        }}\n    }}\n}}\n"
    )
}

/// A workspace of [`COPY_FILES`] beside round 0 of [`EDITED_FILE`]: one copy
/// cluster and one unrelated file to edit.
pub(crate) fn copies_workspace() -> Result<tempfile::TempDir> {
    let workspace = tempfile::tempdir().context("tempdir")?;
    for name in COPY_FILES {
        let stem = name.trim_end_matches(".cs");
        fs::write(workspace.path().join(name), copy_source(stem))
            .with_context(|| format!("write {name}"))?;
    }
    fs::write(workspace.path().join(EDITED_FILE), inventory_source(0))
        .context("write inventory")?;
    Ok(workspace)
}

/// A class around the copied method, named after its file.
fn copy_source(stem: &str) -> String {
    format!(
        "namespace Books{stem}\n{{\n    public class {stem}\n    {{\n        public int Settle(int[] amounts, int limit)\n        {{\n            var total = 0;\n            foreach (var amount in amounts)\n            {{\n                if (amount > limit)\n                {{\n                    total = total + limit;\n                    continue;\n                }}\n                total = total + amount * 2;\n            }}\n            return total - limit;\n        }}\n    }}\n}}\n"
    )
}

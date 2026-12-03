//! [LIVE-SCHEDULER-HEAP-STEADY] Live churn the first tests in this target do not
//! cover: unsaved buffers opened, edited and discarded across many files,
//! `.deslop.toml` rescopes, failed passes under fresh names, renames, rotating
//! edits, a large near-identical cluster, whole-workspace refreshes and the
//! query surface between edits. Every round leaves the workspace as it found
//! it, so heap a measured block leaves behind is a leak.

//! [`startups`] holds the whole-session scenarios: full refreshes, cache-seeded
//! startups and selected-model refresh jobs.

mod startups;

use std::{
    fs,
    path::Path,
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

use anyhow::{Context, Result};
use deslop_core::{
    live::{AnalysisSession, FindSimilarInput, FindSimilarRequest, LiveApi, LiveService},
    pipeline::BufferEdit,
    report::{PairComparisonParams, PairEndpoint, Report, ReportCluster, ReportOccurrence},
};

use super::{
    apply, class_source, seeded_session, shape, ALLOCATOR, EDITED, MAX_GROWTH_BYTES,
    MEASURED_ROUNDS, MEASURING, RESIDENT_FILES, SETTLED, WARM_ROUNDS,
};

/// One round over a session: `count` times, restoring the workspace each time.
type Round = fn(&mut AnalysisSession, &Path, u32) -> Result<()>;

/// Padding every unsaved buffer carries, so a retained copy dwarfs allocator noise.
const BUFFER_PADDING_BYTES: usize = 16_384;

/// Near-identical methods in the large-cluster file.
const LARGE_CLUSTER_METHODS: u32 = 48;

/// Rounds the large-cluster scenario runs; each pass re-pairs a wide family.
const LARGE_WARM_ROUNDS: u32 = 3;
const LARGE_MEASURED_ROUNDS: u32 = 6;

/// Files the rotating-edit scenario touches, resident plus two extras.
const ROTATION_FILES: [&str; 5] = [
    "Ledger.cs",
    "Journal.cs",
    "Statement.cs",
    "Register.cs",
    "Balance.cs",
];

/// The workspace configuration, excluding one file and excluding none
/// ([EXCLUSION] file format: the rules sit under `[defaults]`).
const CONFIG_FILE: &str = ".deslop.toml";
const CONFIG_EXCLUDING_REGISTER: &str = "[defaults]\nexclude = [\"Register.cs\"]\n";
const CONFIG_EXCLUDING_NOTHING: &str = "[defaults]\nexclude = []\n";

/// Heap the measured block added after the warm block: the leak figure under test.
fn heap_growth(session: &mut AnalysisSession, root: &Path, round: Round) -> Result<usize> {
    round(session, root, WARM_ROUNDS)?;
    let warm_heap = ALLOCATOR.current_usage();
    round(session, root, MEASURED_ROUNDS)?;
    Ok(ALLOCATOR.current_usage().saturating_sub(warm_heap))
}

/// Requires `grown` to sit within the bound, naming the scenario that produced it.
fn assert_steady(grown: usize, scenario: &str, rounds: u32) {
    assert!(
        grown <= MAX_GROWTH_BYTES,
        "{scenario}: {rounds} rounds that each restore the workspace left {grown} more heap bytes held: past the {MAX_GROWTH_BYTES}-byte bound, so a round leaks"
    );
}

/// Requires the session to report the same shape it reported when cold.
fn assert_steady_shape(session: &mut AnalysisSession, cold: (usize, usize, usize)) -> Result<()> {
    assert_eq!(
        shape(session)?,
        cold,
        "the same workspace gives the same report"
    );
    Ok(())
}

/// A class named `stem` carrying a padding comment, as an editor's unsaved text.
fn padded_source(stem: &str, body: &str) -> String {
    format!(
        "{}\n// {}\n",
        class_source(stem, body),
        "x".repeat(BUFFER_PADDING_BYTES)
    )
}

/// Opens, edits and discards a buffer for the file `round` rotates onto.
/// Hands each successive rotation round the next file, in file order.
static ROTATION: LazyLock<Mutex<std::iter::Cycle<std::slice::Iter<'static, &'static str>>>> =
    LazyLock::new(|| Mutex::new(ROTATION_FILES.iter().cycle()));

/// The file the next rotation round touches.
fn rotation_file() -> Result<&'static str> {
    ROTATION
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .next()
        .copied()
        .context("the rotation cycle always yields a file")
}

/// Opens, edits and discards a buffer for the file `round` rotates onto.
/// A whole-buffer replacement of `stem`'s class carrying `body`, padded.
fn buffer_edit(stem: &str, body: &str) -> BufferEdit {
    BufferEdit {
        range: None,
        text: padded_source(stem, body),
    }
}

fn buffer_cycle(session: &mut AnalysisSession, root: &Path, _round: u32) -> Result<()> {
    let name = rotation_file()?;
    let path = root.join(name);
    let stem = name.trim_end_matches(".cs");
    session
        .open_buffer(&path, padded_source(stem, SETTLED))
        .map(drop)
        .context("open buffer")?;
    session
        .edit_buffer(&path, &[buffer_edit(stem, EDITED)])
        .map(drop)
        .context("edit buffer")?;
    session
        .close_buffer(&path)
        .map(drop)
        .context("close buffer")
}

/// A workspace holding every rotation file beside the resident duplicates.
fn rotation_root() -> Result<tempfile::TempDir> {
    let workspace = tempfile::tempdir().context("tempdir")?;
    ROTATION_FILES
        .iter()
        .skip(RESIDENT_FILES.len())
        .try_for_each(|name| super::write(workspace.path(), name, SETTLED))?;
    Ok(workspace)
}

/// [LIVE-OPEN-BUFFERS] Opening, editing and discarding unsaved buffers across
/// files must leave nothing behind: neither the editor text nor its analysed
/// copy, version or acknowledgement outlives `didClose`.
#[test]
fn unsaved_buffer_cycles_across_files_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = rotation_root()?;
    let root = workspace.path();
    let mut session = seeded_session(root)?;
    let cold = shape(&session)?;
    let grown = heap_growth(&mut session, root, buffer_cycle)?;
    assert_steady_shape(&mut session, cold)?;
    assert_steady(
        grown,
        "open, edit and discard unsaved buffers across files",
        MEASURED_ROUNDS,
    );
    Ok(())
}

/// Writes `.deslop.toml` to exclude `Register.cs`, applies, then re-admits it.
fn config_cycle(session: &mut AnalysisSession, root: &Path, _round: u32) -> Result<()> {
    let config = root.join(CONFIG_FILE);
    fs::write(&config, CONFIG_EXCLUDING_REGISTER).context("write excluding config")?;
    apply(session, root, &[CONFIG_FILE])?;
    let analysed = session.report().files_analysed;
    assert_eq!(
        analysed,
        RESIDENT_FILES.len(),
        "excluding Register.cs drops it from the corpus"
    );
    fs::write(&config, CONFIG_EXCLUDING_NOTHING).context("write admitting config")?;
    apply(session, root, &[CONFIG_FILE])
}

/// [LIVE-CONFIG-LIVE] Toggling an exclusion back and forth re-scopes the whole
/// corpus twice per round; neither the reloaded config, the rebuilt ignore
/// matcher nor the re-evaluated corpus may keep the other scope's memory.
#[test]
fn config_rescope_rounds_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let mut session = seeded_session(root)?;
    let cold = shape(&session)?;
    let grown = heap_growth(&mut session, root, config_cycle)?;
    assert_eq!(
        shape(&session)?,
        cold,
        "the same workspace gives the same report"
    );
    fs::remove_file(root.join(CONFIG_FILE)).context("remove config")?;
    assert_steady(
        grown,
        "exclude and re-admit a file through .deslop.toml",
        MEASURED_ROUNDS,
    );
    Ok(())
}

/// Bytes that are not valid UTF-8, then a class tree-sitter cannot parse.
const INVALID_UTF8: &[u8] = b"namespace Books { public class \xff\xfe Broken { int x = \x80; } }\n";
const PARSE_ERROR: &str = "namespace Books { public class Broken { void F( { ;;; } }\n";

/// Breaks a resident file three ways under a fresh name, then repairs it.
fn failure_cycle(session: &mut AnalysisSession, root: &Path, round: u32) -> Result<()> {
    let name = format!("Broken{round:04}.cs");
    let path = root.join(&name);
    fs::write(&path, INVALID_UTF8).context("write invalid utf-8")?;
    apply(session, root, &[name.as_str()])?;
    fs::write(&path, PARSE_ERROR).context("write parse error")?;
    apply(session, root, &[name.as_str()])?;
    super::write(root, &name, SETTLED)?;
    apply(session, root, &[name.as_str()])?;
    fs::remove_file(&path).context("delete repaired file")?;
    apply(session, root, &[name.as_str()])
}

/// [LANG-CAND-OSPREY-UNPARSED] A file that cannot be analysed is named on the
/// skip list and leaves it once repaired or deleted. Under a name no earlier
/// round used, neither the skip entry nor its reason may outlive the file.
#[test]
fn failed_passes_under_fresh_names_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let mut session = seeded_session(root)?;
    let cold = shape(&session)?;
    let grown = heap_growth(&mut session, root, failure_cycle)?;
    assert_eq!(
        shape(&session)?,
        cold,
        "the same workspace gives the same report"
    );
    assert_steady(
        grown,
        "break and repair a freshly named file",
        MEASURED_ROUNDS,
    );
    Ok(())
}

/// Renames `Register.cs` to a fresh name and back, applying both ends each time.
fn rename_cycle(session: &mut AnalysisSession, root: &Path, round: u32) -> Result<()> {
    let original = "Register.cs";
    let renamed = format!("Renamed{round:04}.cs");
    fs::rename(root.join(original), root.join(&renamed)).context("rename away")?;
    apply(session, root, &[original, renamed.as_str()])?;
    fs::rename(root.join(&renamed), root.join(original)).context("rename back")?;
    apply(session, root, &[original, renamed.as_str()])
}

/// [LIVE-WATCHER-DIRECTORIES] A rename to a name no earlier round used and back
/// issues a fresh file handle each time; the retired handles, path keys and
/// ignore-rule entries under the departed name must go with them.
#[test]
fn rename_rounds_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let mut session = seeded_session(root)?;
    let cold = shape(&session)?;
    let grown = heap_growth(&mut session, root, rename_cycle)?;
    assert_eq!(
        shape(&session)?,
        cold,
        "the same workspace gives the same report"
    );
    assert_steady(grown, "rename a file away and back", MEASURED_ROUNDS);
    Ok(())
}

/// Appends an extra method to the file `round` rotates onto, then removes it.
fn rotation_cycle(session: &mut AnalysisSession, root: &Path, _round: u32) -> Result<()> {
    let name = rotation_file()?;
    let stem = name.trim_end_matches(".cs");
    let grown = format!(
        "{}    public int Extra(int[] amounts) {{ return amounts.Length; }}\n}}\n}}\n",
        class_source(stem, SETTLED).trim_end_matches("}}\n}}\n")
    );
    fs::write(root.join(name), grown).context("write grown file")?;
    apply(session, root, &[name])?;
    super::write(root, name, SETTLED)?;
    apply(session, root, &[name])
}

/// Edits rotating across several files splice the flat corpus store in a
/// different segment position each time; neither the store, the pair ledger
/// nor the carried verdicts may keep the rotation's peak capacity.
#[test]
fn rotating_edits_across_files_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = rotation_root()?;
    let root = workspace.path();
    let mut session = seeded_session(root)?;
    let cold = shape(&session)?;
    let grown = heap_growth(&mut session, root, rotation_cycle)?;
    assert_steady_shape(&mut session, cold)?;
    assert_steady(
        grown,
        "append and remove a method across rotating files",
        MEASURED_ROUNDS,
    );
    Ok(())
}

/// A class holding `count` near-identical methods whose loops carry `body`.
fn many_methods_source(count: u32, body: &str) -> String {
    let method = |index: u32| {
        format!(
            "        public int M{index}(int[] amounts)\n        {{\n            var total = 0;\n            foreach (var amount in amounts)\n            {{\n                {body}\n                if (total > 1000)\n                {{\n                    total = total / 2;\n                }}\n            }}\n            return total;\n        }}\n"
        )
    };
    format!(
        "namespace Books\n{{\n    public class Many\n    {{\n{}    }}\n}}\n",
        (0..count).map(method).collect::<String>()
    )
}

/// The large-cluster file, written with `body` in every method.
fn write_many(root: &Path, body: &str) -> Result<()> {
    fs::write(
        root.join(LARGE_CLUSTER_FILE),
        many_methods_source(LARGE_CLUSTER_METHODS, body),
    )
    .context("write large cluster file")
}

/// The file holding the large near-identical family.
const LARGE_CLUSTER_FILE: &str = "Many.cs";

/// Swaps every method body in the large family, then swaps it back.
fn large_cluster_cycle(session: &mut AnalysisSession, root: &Path, _round: u32) -> Result<()> {
    write_many(root, EDITED)?;
    apply(session, root, &[LARGE_CLUSTER_FILE])?;
    write_many(root, SETTLED)?;
    apply(session, root, &[LARGE_CLUSTER_FILE])
}

/// [CLONE-KIND-FOLD] A family of hundreds of near-identical members exercises
/// the pair-kind memo, the overlap endpoint facts and the carried folds on
/// every edit; a memo keyed on anything that outlives its generation would
/// grow with every swap of the family's bodies.
/// Heap `rounds` body swaps of the large family leave behind, after `warm` more.
fn large_cluster_growth(
    session: &mut AnalysisSession,
    root: &Path,
    warm: u32,
    rounds: u32,
) -> Result<usize> {
    large_cluster_cycle(session, root, warm)?;
    let warm_heap = ALLOCATOR.current_usage();
    large_cluster_cycle(session, root, rounds)?;
    Ok(ALLOCATOR.current_usage().saturating_sub(warm_heap))
}

#[test]
fn large_cluster_body_swaps_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let mut session = seeded_session(root)?;
    write_many(root, SETTLED)?;
    apply(&mut session, root, &[LARGE_CLUSTER_FILE])?;
    let cold = shape(&session)?;
    let grown = large_cluster_growth(&mut session, root, LARGE_WARM_ROUNDS, LARGE_MEASURED_ROUNDS)?;
    assert_steady_shape(&mut session, cold)?;
    assert_steady(
        grown,
        "swap a large near-identical family's bodies",
        LARGE_MEASURED_ROUNDS,
    );
    Ok(())
}

/// The first cluster's first two occurrences as an explicit pair comparison.
fn pair_params(cluster: &ReportCluster) -> Result<PairComparisonParams> {
    let endpoint = |occurrence: &ReportOccurrence| PairEndpoint {
        path: occurrence.path.clone(),
        start_byte: occurrence.start_byte,
        end_byte: occurrence.end_byte,
    };
    let left = cluster
        .occurrences
        .first()
        .context("cluster holds an occurrence")?;
    let right = cluster
        .occurrences
        .get(1)
        .context("cluster holds two occurrences")?;
    Ok(PairComparisonParams {
        left: endpoint(left),
        right: endpoint(right),
    })
}

/// The report reads an agent issues between edits: deltas, file and range
/// scopes, and the stable-id lookup.
async fn query_report_reads(service: &LiveService) -> Result<()> {
    let generation = service.session().lock().await.generation();
    let report = service.report_get().await;
    let cluster = report.clusters.first().context("report holds a cluster")?;
    let occurrence = cluster
        .occurrences
        .first()
        .context("cluster holds an occurrence")?;
    let path = &occurrence.path;
    let _delta = service.report_delta(generation.saturating_sub(1)).await;
    let _file = service.report_for_file(path).await;
    let _range = service
        .report_for_range(path, occurrence.start_byte, occurrence.end_byte)
        .await;
    let _by_id = service.cluster_by_id(&cluster.id);
    query_measurements(service, &report, cluster).await
}

/// The measuring reads an agent issues between edits: an explicit pair
/// comparison, a snippet lookup and the cluster masses.
async fn query_measurements(
    service: &LiveService,
    report: &Report,
    cluster: &ReportCluster,
) -> Result<()> {
    let pair = pair_params(cluster)?;
    let _pair = service.pair_compare(&pair).await;
    let request = FindSimilarRequest {
        input: FindSimilarInput::Snippet {
            snippet: class_source("Ledger", SETTLED),
            language: "csharp".to_owned(),
        },
        max_results: None,
    };
    let _similar = service.find_similar(&request).await;
    let _masses = service.all_cluster_masses().await;
    let _buffers = service.report_with_buffers().await.1;
    let _schema: String = report.schema_doc.clone();
    Ok(())
}

/// One served edit round followed by the full query surface, on `runtime`.
fn served_query_round(
    runtime: &tokio::runtime::Runtime,
    service: &LiveService,
    root: &Path,
) -> Result<()> {
    let mut edits = |names: &[&str]| runtime.block_on(super::apply_served(service, root, names));
    super::round(root, &mut edits)?;
    runtime.block_on(query_report_reads(service))
}

/// [LIVE-QUERY-API] The read surface between edits clones clusters, parses
/// snippets and measures pairs; nothing a query allocates may be retained by
/// the session it read from.
/// A current-thread runtime the served scenarios drive by hand.
fn current_thread_runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .context("runtime")
}

/// Heap `count` served query rounds leave behind after `warm` of them.
fn served_query_growth(service: &LiveService, root: &Path, warm: u32, count: u32) -> Result<usize> {
    let runtime = current_thread_runtime()?;
    let rounds =
        |rounds: u32| (0..rounds).try_for_each(|_| served_query_round(&runtime, service, root));
    rounds(warm)?;
    let warm_heap = ALLOCATOR.current_usage();
    rounds(count)?;
    Ok(ALLOCATOR.current_usage().saturating_sub(warm_heap))
}

#[test]
fn query_rounds_between_edits_return_the_heap_to_where_it_was() -> Result<()> {
    let _turn = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let service = LiveService::new(Arc::new(tokio::sync::Mutex::new(seeded_session(root)?)));
    let grown = served_query_growth(&service, root, WARM_ROUNDS, MEASURED_ROUNDS)?;
    assert_steady(
        grown,
        "edit, then read every query surface",
        MEASURED_ROUNDS,
    );
    Ok(())
}

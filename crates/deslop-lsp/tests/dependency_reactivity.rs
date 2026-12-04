//! LSP E2E regression for the live half of
//! [CONFIG-EXCLUDE-DEPENDENCIES]. The real filesystem watcher must honour
//! the same opt-in as the cold pipeline scan.

use std::{
    fs,
    io::BufReader,
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout},
    time::Duration,
};

use anyhow::{Context, Result};
use common::{
    at, fixture, handshake, path as json_path,
    reports::{assert_initialize_contract, assert_report_shell, dependency_workspace},
    spawn_lsp_guarded, wait_for_report_matching, LspGuard,
};

use crate::common;

const REPORT_TIMEOUT: Duration = Duration::from_secs(20);
const FILES: [&str; 2] = ["Alpha.cs", "Beta.cs"];
const CLUSTERS_FIELD: &str = "clusters";
const METRICS_FIELD: &str = "metrics";
const FILES_ANALYSED_FIELD: &str = "files_analysed";
const DUPLICATED_FILES_FIELD: &str = "duplicated_files";
const DUPLICATION_PERCENT_FIELD: &str = "duplication_percent";
/// Root Alpha.cs, root Beta.cs and the dependency's Alpha.cs: the dependency's
/// Beta.cs is rewritten to unrelated code, so it alone leaves the population.
const DUPLICATED_AFTER_DEPENDENCY_EDIT: u64 = 3;
const FULLY_DUPLICATED_PERCENT: f64 = 100.0;
/// Files the cold scan analyses: the two first-party copies and the
/// dependency's two, both opted in.
const COLD_FILES_ANALYSED: u64 = 4;

/// The opted-in dependency workspace with its LSP up and handshaken.
struct DependencyLsp {
    workspace: tempfile::TempDir,
    guard: LspGuard,
    root: PathBuf,
    initialize: serde_json::Value,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

/// Builds the dependency workspace, starts its live LSP and completes the
/// handshake; the initialize response is returned for the caller to check.
fn dependency_lsp() -> Result<DependencyLsp> {
    let (workspace, root) = dependency_workspace()?;
    seed_workspace(&root)?;
    let (guard, mut stdin, mut stdout) = spawn_lsp_guarded(&root)?;
    let initialize = handshake(&mut stdin, &mut stdout)?;
    Ok(DependencyLsp {
        workspace,
        guard,
        root,
        initialize,
        stdin,
        stdout,
    })
}

/// The cold report over the four first-party files, shell-checked.
fn initial_report(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
) -> Result<serde_json::Value> {
    let initial = wait_for_report_matching(stdin, stdout, REPORT_TIMEOUT, |report| {
        at(report, FILES_ANALYSED_FIELD).as_u64() == Some(COLD_FILES_ANALYSED)
    })?;
    assert_initial_report(&initial);
    Ok(initial)
}

/// [PRINCIPLES-LIVE-IS-REACTIVE] `include_dependencies = true` governs the
/// whole watcher → scheduler → report loop. A first-party edit proves the OS
/// watcher is running before a new dependency source file is exercised.
#[test]
fn opted_in_dependency_creation_refreshes_the_live_lsp_report() -> Result<()> {
    let DependencyLsp {
        workspace: _workspace,
        guard: _guard,
        root,
        initialize: _initialize,
        mut stdin,
        mut stdout,
    } = dependency_lsp()?;
    let initial = initial_report(&mut stdin, &mut stdout)?;

    let first_party = root.join("Beta.cs");
    let first_party_source = fs::read_to_string(&first_party)?;
    fs::write(&first_party, unrelated_csharp())?;
    let changed = wait_for_report_matching(&mut stdin, &mut stdout, REPORT_TIMEOUT, |report| {
        at(report, CLUSTERS_FIELD) != at(&initial, CLUSTERS_FIELD)
    })?;
    assert_changed_report(&changed, &initial);

    fs::write(&first_party, first_party_source)?;
    let restored = wait_for_report_matching(&mut stdin, &mut stdout, REPORT_TIMEOUT, |report| {
        at(report, CLUSTERS_FIELD) == at(&initial, CLUSTERS_FIELD)
    })?;
    assert_eq!(
        at(&restored, METRICS_FIELD),
        at(&initial, METRICS_FIELD),
        "restore must converge"
    );

    let dependency = root.join("node_modules/pkg/Gamma.cs");
    let _bytes = fs::copy(fixture("csharp-small").join("Alpha.cs"), &dependency)?;
    let dependency_changed =
        wait_for_report_matching(&mut stdin, &mut stdout, REPORT_TIMEOUT, |report| {
            at(report, FILES_ANALYSED_FIELD).as_u64() == Some(5)
        })?;
    assert_eq!(
        at(&dependency_changed, FILES_ANALYSED_FIELD),
        5,
        "new dependency source must be analysed"
    );
    assert_ne!(
        at(&dependency_changed, CLUSTERS_FIELD),
        at(&restored, CLUSTERS_FIELD)
    );
    assert_ne!(
        at(&dependency_changed, METRICS_FIELD),
        at(&restored, METRICS_FIELD)
    );
    Ok(())
}

/// [PRINCIPLES-LIVE-IS-REACTIVE] Opted-in dependency files are first-class
/// live corpus members after the cold scan: editing one must drive the same
/// watcher → scheduler → report transition as editing a first-party file.
#[test]
fn opted_in_dependency_edit_refreshes_clusters_metrics_and_occurrences() -> Result<()> {
    let DependencyLsp {
        workspace: _workspace,
        guard: _guard,
        root,
        initialize,
        mut stdin,
        mut stdout,
    } = dependency_lsp()?;
    assert_initialize_contract(&initialize);

    let initial = initial_report(&mut stdin, &mut stdout)?;
    assert_eq!(
        json_path(&initial, &[METRICS_FIELD, "duplicated_files"]),
        4,
        "{initial:#}"
    );

    fs::write(root.join("node_modules/pkg/Beta.cs"), unrelated_csharp())?;
    let changed = wait_for_report_matching(&mut stdin, &mut stdout, REPORT_TIMEOUT, |report| {
        at(report, FILES_ANALYSED_FIELD).as_u64() == Some(4)
            && at(report, CLUSTERS_FIELD) != at(&initial, CLUSTERS_FIELD)
    })?;

    assert_changed_report(&changed, &initial);
    let duplicated_files = json_path(&changed, &[METRICS_FIELD, DUPLICATED_FILES_FIELD])
        .as_u64()
        .with_context(|| {
            format!("metrics.{DUPLICATED_FILES_FIELD} must be a count: {changed:#}")
        })?;
    assert_eq!(
        duplicated_files, DUPLICATED_AFTER_DEPENDENCY_EDIT,
        "the unrelated dependency leaves the duplicate population; both first-party copies \
         and the dependency's own copy stay: {changed:#}"
    );
    let percent = json_path(&changed, &[METRICS_FIELD, DUPLICATION_PERCENT_FIELD])
        .as_f64()
        .with_context(|| {
            format!("metrics.{DUPLICATION_PERCENT_FIELD} must be a number: {changed:#}")
        })?;
    assert!(
        percent > 0.0 && percent < FULLY_DUPLICATED_PERCENT,
        "the edited corpus is part duplicated, not {percent}%: {changed:#}"
    );
    Ok(())
}

fn seed_workspace(root: &Path) -> Result<()> {
    copy_pair(root)?;
    copy_pair(&root.join("node_modules/pkg"))?;
    fs::write(
        root.join(".deslop.toml"),
        "[analysis]\ninclude_dependencies = true\n",
    )?;
    Ok(())
}

fn copy_pair(destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    let source = fixture("csharp-small");
    for file in FILES {
        let _bytes = fs::copy(source.join(file), destination.join(file))?;
    }
    Ok(())
}

/// The cold-scan report: the full published shell over the four
/// first-party files. Uses the shared shell assertion rather than a
/// local subset of it, so this suite also pins the wire contract —
/// `min_nodes`, `tool_version`, the slim `schema_doc`, and the hint
/// arrays — that a local copy silently stopped checking.
fn assert_initial_report(report: &serde_json::Value) {
    assert_report_shell(report, 4);
}

fn assert_changed_report(changed: &serde_json::Value, previous: &serde_json::Value) {
    assert_eq!(
        at(changed, FILES_ANALYSED_FIELD),
        4,
        "edited source stays analysed"
    );
    assert_ne!(
        at(changed, CLUSTERS_FIELD),
        at(previous, CLUSTERS_FIELD),
        "cluster wire must refresh"
    );
    assert_ne!(
        at(changed, METRICS_FIELD),
        at(previous, METRICS_FIELD),
        "metrics must refresh"
    );
}

fn unrelated_csharp() -> &'static str {
    "namespace Unique { public class Isolated { public string Describe(string value) { return value.Length.ToString(); } } }\n"
}

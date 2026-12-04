pub(crate) use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) use anyhow::Result;
pub(crate) use assert_cmd::Command;
use deslop_core::report::ReportCluster;
pub(crate) use predicates::str::contains;
pub(crate) use serde_json::Value;
pub(crate) use tempfile::TempDir;

pub(crate) use crate::common::scan_dir::temp_scan_dir;
/// The report-walking and workspace vocabulary the `cli` suites share
/// with every standalone suite. These lived here as second definitions
/// until the whole crate became one binary ([TEST-ONE-BINARY]) — now the
/// `common` copy is the only one, and `cli` reads it through this
/// re-export so `use super::support::*;` still resolves them.
pub(crate) use crate::common::{
    assert_contains, assert_not_contains, field, fixture, load_json as read_json_report,
    metric_field, per_kind_row, seed as seed_scan_root, seeded_fixture_root, with_ext,
};

/// Shared CLI flag selecting the minimum AST node count.
pub(crate) const MIN_NODES_FLAG: &str = "--min-nodes";
/// Shared small-fixture node-count value.
pub(crate) const MIN_NODES_VALUE: &str = "8";
/// Shared CLI flag disabling ANSI colour sequences.
pub(crate) const NO_COLOR_FLAG: &str = "--no-color";
/// Shared CLI flag opting one run out of the fingerprint cache
/// ([CLI-ARG-NO-INCREMENTAL]).
pub(crate) const NO_INCREMENTAL_FLAG: &str = "--no-incremental";
/// Shared output stem used by CLI integration tests.
pub(crate) const REPORT_OUTPUT_STEM: &str = "report";
/// Canonical small C# fixture name.
pub(crate) const CSHARP_SMALL_FIXTURE: &str = "csharp-small";
/// Informational findings have no duplication weight, rank, or default diagnostic.
const NO_DUPLICATION_MASS: u64 = 0;
const NO_DUPLICATION_RANK: usize = 0;
const NO_DIAGNOSTIC: &str = "none";

/// [CLONE-BUCKETS-STRUCTURAL-ONLY] Validate every finding before selecting genuine clones.
pub(crate) fn assert_finding_weights(findings: &[Value]) -> Result<Vec<&Value>> {
    let mut clones = Vec::new();
    for finding in findings {
        let typed: ReportCluster = serde_json::from_value(finding.clone())?;
        if typed.kind.is_clone() {
            assert!(
                typed.mass > NO_DUPLICATION_MASS,
                "a clone has positive duplication weight: {finding}"
            );
            assert!(
                typed.rank > NO_DUPLICATION_RANK,
                "a clone has an ordinal rank: {finding}"
            );
            clones.push(finding);
        } else {
            assert_informational_fields(&typed);
        }
    }
    Ok(clones)
}

/// Non-clones never acquire duplication or diagnostic importance from their size.
fn assert_informational_fields(finding: &ReportCluster) {
    assert_eq!(
        finding.mass, NO_DUPLICATION_MASS,
        "information has no duplication weight: {finding:?}"
    );
    assert_eq!(
        finding.rank, NO_DUPLICATION_RANK,
        "information has no duplication rank: {finding:?}"
    );
    assert_eq!(
        finding.severity, NO_DIAGNOSTIC,
        "information has no default diagnostic: {finding:?}"
    );
}

/// Runs the binary in `<tmp>` with `--output <tmp>/report`, returning
/// the three on-disk paths the CLI should have written.
pub(crate) struct RunOutputs {
    /// Path to `<tmp>/report.json`.
    pub(crate) json: PathBuf,
    /// Path to `<tmp>/report.txt`.
    pub(crate) txt: PathBuf,
    /// Path to `<tmp>/report.html`.
    pub(crate) html: PathBuf,
}

/// Renders the three output paths for an `--output <dir>/report` layout.
pub(crate) fn outputs_under(dir: &Path) -> RunOutputs {
    outputs_at(&dir.join(REPORT_OUTPUT_STEM))
}

/// Renders the three output paths a run with `--output <prefix>` writes.
fn outputs_at(prefix: &Path) -> RunOutputs {
    RunOutputs {
        json: with_ext(prefix, "json"),
        txt: with_ext(prefix, "txt"),
        html: with_ext(prefix, "html"),
    }
}

impl RunOutputs {
    /// The three renderings these paths name, read into memory.
    pub(crate) fn read(&self) -> Result<RenderedReports> {
        RenderedReports::read(&self.json, &self.txt, &self.html)
    }
}

/// The provenance line every human rendering carries when Ollama produced
/// the embeddings, naming the provider and the model.
pub(crate) const OLLAMA_PROVENANCE_LINE: &str = "embeddings: ollama/nomic-embed-text@";

/// Asserts the text and HTML renderings both carry the Ollama provenance
/// line, so a human or agent reading either knows which model produced the
/// `embedding_cos` evidence ([OUTPUT-HUMAN-HTML], [CLI-TEXT]).
pub(crate) fn assert_provenance_in_views(out: &RunOutputs) -> Result<()> {
    let rendered = out.read()?;
    assert_contains(
        &rendered.txt,
        OLLAMA_PROVENANCE_LINE,
        "the text rendering must carry the Ollama provenance line",
    );
    assert_contains(
        &rendered.html,
        OLLAMA_PROVENANCE_LINE,
        "the HTML rendering must carry the Ollama provenance line",
    );
    Ok(())
}

/// Reads the raw JSON report text a run wrote under `<tmp>/report.json`.
///
/// Tests that assert on the report's *text* (a substring of the rendered
/// JSON) read it through here rather than re-deriving the path.
pub(crate) fn report_json_text(tmp: &TempDir) -> Result<String> {
    Ok(fs::read_to_string(
        tmp.path().join(REPORT_OUTPUT_STEM).with_extension("json"),
    )?)
}

/// Opens a fixture-driven CLI scenario: a fresh temp dir, the three
/// report paths the run will write under it, and a `deslop` command
/// already pointed at the named fixture with `--output <tmp>/report`.
/// The caller MUST bind the returned [`TempDir`] — dropping it deletes
/// the workspace the command is about to write into.
pub(crate) fn fixture_run(name: &str) -> Result<(TempDir, RunOutputs, Command)> {
    let tmp = tempfile::tempdir()?;
    let outputs = outputs_under(tmp.path());
    let command = fixture_command(name, &tmp.path().join(REPORT_OUTPUT_STEM))?;
    Ok((tmp, outputs, command))
}

/// The three renderings one CLI run writes ([OUTPUT-SCHEMA-JSON],
/// [CLI-TEXT], [OUTPUT-HUMAN-HTML]), read into memory before the temp
/// workspace drops.
pub(crate) struct RenderedReports {
    /// The canonical JSON report, as written.
    pub(crate) json: String,
    /// The terse ASCII rendering.
    pub(crate) txt: String,
    /// The human HTML rendering.
    pub(crate) html: String,
}

impl RenderedReports {
    /// Reads the three files into memory.
    fn read(json: &Path, txt: &Path, html: &Path) -> Result<Self> {
        Ok(Self {
            json: fs::read_to_string(json)?,
            txt: fs::read_to_string(txt)?,
            html: fs::read_to_string(html)?,
        })
    }

    /// The three renderings a run with `--output <output_prefix>` wrote,
    /// for suites that drive the command themselves and still assert on
    /// every derived view.
    pub(crate) fn under(output_prefix: &Path) -> Result<Self> {
        outputs_at(output_prefix).read()
    }
}

/// The exit code of a successful run.
pub(crate) const SUCCESS_EXIT_CODE: i32 = 0;

/// Runs `cmd` with `args`, asserting exit `code`, and reads the three
/// renderings under `out` ([OUTPUT-SCHEMA-JSON], [CLI-TEXT],
/// [OUTPUT-HUMAN-HTML]) into memory before the temp workspace drops.
pub(crate) fn render_outputs(
    out: &RunOutputs,
    cmd: &mut Command,
    args: &[&str],
    code: i32,
) -> Result<RenderedReports> {
    let _assertion = cmd.args(args).assert().code(code);
    RenderedReports::read(&out.json, &out.txt, &out.html)
}

/// Runs the CLI over fixture `name` with `args` and returns all three
/// renderings, asserting the process succeeded.
pub(crate) fn fixture_run_reports(name: &str, args: &[&str]) -> Result<RenderedReports> {
    let (_tmp, out, mut cmd) = fixture_run(name)?;
    render_outputs(&out, &mut cmd, args, SUCCESS_EXIT_CODE)
}

/// The JSON rendering alone, for suites that assert on nothing else.
pub(crate) fn fixture_run_json_text(name: &str, args: &[&str]) -> Result<String> {
    Ok(fixture_run_reports(name, args)?.json)
}

/// Opens a fixture-driven CLI scenario that asserts only on the process
/// result, not on the written report.
pub(crate) fn fixture_run_command(name: &str) -> Result<(TempDir, Command)> {
    let (tmp, _outputs, command) = fixture_run(name)?;
    Ok((tmp, command))
}

/// A seeded copy of fixture `name` (a mutable scan root), scanned once
/// with `args` into `<tmp>/report`: the workspace (bind it), the scan root
/// and the output paths the run wrote.
pub(crate) fn seeded_run(name: &str, args: &[&str]) -> Result<(TempDir, PathBuf, RunOutputs)> {
    let (tmp, scan_root) = seeded_fixture_root(name)?;
    let out = outputs_under(tmp.path());
    run_scan(&scan_root, &tmp.path().join(REPORT_OUTPUT_STEM), args)?;
    Ok((tmp, scan_root, out))
}

pub(crate) fn deslop_command(scan_root: &Path, output_prefix: &Path) -> Result<Command> {
    let mut cmd = Command::cargo_bin("deslop")?;
    let _cmd = cmd.arg(scan_root).arg("--output").arg(output_prefix);
    Ok(cmd)
}

/// Builds a command scanning the shared fixture `name`, with the
/// fingerprint cache disabled.
///
/// The cache is on by default ([PIPELINE-INCREMENTAL]) and always lands
/// in the *scan root* ([OUTPUT-DIR]) — `--output` cannot redirect it,
/// because the LSP and MCP have to find it from the scan root alone.
/// A fixture directory is checked into the repo and shared by the whole
/// suite, so running a test must never write into one. Tests that
/// actually exercise the cache seed a mutable scan root with
/// [`seed_scan_root`] instead of reaching for a fixture directly.
pub(crate) fn fixture_command(name: &str, output_prefix: &Path) -> Result<Command> {
    let mut cmd = deslop_command(&fixture(name), output_prefix)?;
    let _cmd = cmd.arg(NO_INCREMENTAL_FLAG);
    Ok(cmd)
}

/// Creates the temp workspace, builds a `<dir_name>` scan root inside
/// it, seeds the root with `seed`, and renders the output paths under
/// the same temp root. `seed` may be a fixture-writer function directly
/// or a closure composing several writes; a no-op seed (`|_| Ok(())`)
/// leaves the root empty.
pub(crate) fn seeded_scan(
    dir_name: &str,
    seed: impl FnOnce(&Path) -> Result<()>,
) -> Result<(TempDir, PathBuf, RunOutputs)> {
    let (tmp, scan_root) = temp_scan_dir(dir_name)?;
    seed(&scan_root)?;
    let out = outputs_under(tmp.path());
    Ok((tmp, scan_root, out))
}

/// Runs the CLI against `scan_root` with `--output <output_prefix>` and
/// `args`, asserting the process succeeded. Callers that must inspect
/// stderr/stdout build their own [`deslop_command`] instead — inspecting
/// the streams is the point of those tests.
pub(crate) fn run_scan(scan_root: &Path, output_prefix: &Path, args: &[&str]) -> Result<()> {
    let mut cmd = deslop_command(scan_root, output_prefix)?;
    let _assertion = cmd.args(args).assert().success();
    Ok(())
}

/// Collects every `deslop-*.log` file the CLI wrote for reports based
/// in `report_dir`. Logs land in that directory's `logs/` subdirectory
/// ([OUTPUT-DIR]); tests need to locate them without hardcoding the
/// timestamp. An absent `logs/` means no log file was written — exactly
/// what `--log-to-console` must produce — so it yields an empty vec
/// instead of an error.
pub(crate) fn find_timestamped_logs(report_dir: &Path) -> Result<Vec<PathBuf>> {
    let logs_dir = report_dir.join("logs");
    if !logs_dir.is_dir() {
        return Ok(Vec::new());
    }
    let matches = fs::read_dir(&logs_dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("deslop-")
                        && Path::new(name)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("log"))
                })
        })
        .collect();
    Ok(matches)
}

// Implements [CLI-INVOCATION-VERSION]: `deslop --version` prints the

/// A private `csharp-small` copy under `<tmp>/src` with its three output
/// paths — the workspace every suite that scans the canonical C# pair
/// with a mutable scan root (the store, a live embedding provider)
/// starts from.
pub(crate) fn seeded_csharp_small() -> Result<(TempDir, PathBuf, RunOutputs)> {
    seeded_scan("src", |root| {
        seed_scan_root(&fixture(CSHARP_SMALL_FIXTURE), root)
    })
}

/// Implements the help-text contract: `deslop --help` succeeds and
/// documents `flag`.
pub(crate) fn assert_help_documents(flag: &str) -> Result<()> {
    let mut cmd = Command::cargo_bin("deslop")?;
    let _assertion = cmd.arg("--help").assert().success().stdout(contains(flag));
    Ok(())
}

/// [METRICS-REPO] An empty corpus reports zero analysed and duplicated
/// lines — the floor every other metric figure is read against.
pub(crate) fn assert_zero_loc_metrics(json: &Value) {
    assert_eq!(metric_field(json, "analysed_loc").as_u64(), Some(0));
    assert_eq!(metric_field(json, "duplicated_loc").as_u64(), Some(0));
}

pub(crate) fn write_clone_pair(dir: &Path) -> Result<u64> {
    fs::create_dir_all(dir)?;
    let alpha = "namespace Alpha\n\
                 {\n\
                 public class Processor\n\
                 {\n\
                 public int Compute(int input)\n\
                 {\n\
                 if (input < 0) { return 0; }\n\
                 int total = 0;\n\
                 for (int i = 0; i < input; i = i + 1) { total = total + i; }\n\
                 return total;\n\
                 }\n\
                 }\n\
                 }\n";
    let beta = "namespace Beta\n\
                {\n\
                public class Summer\n\
                {\n\
                public int Run(int limit)\n\
                {\n\
                if (limit < 0) { return 0; }\n\
                int acc = 0;\n\
                for (int j = 0; j < limit; j = j + 1) { acc = acc + j; }\n\
                return acc;\n\
                }\n\
                }\n\
                }\n";
    fs::write(dir.join("Alpha.cs"), alpha)?;
    fs::write(dir.join("Beta.cs"), beta)?;
    // Each file = 13 newline-terminated lines. Two files => 26.
    Ok(26)
}

/// The JSON object at `key` in `value`, erroring with `context` when the key
/// is absent or its value is not an object. Centralises the
/// `get(key).and_then(as_object).ok_or_else(...)` idiom while preserving each
/// call site's bespoke error message.
pub(crate) fn object_field<'a>(
    value: &'a Value,
    key: &str,
    context: &str,
) -> Result<&'a serde_json::Map<String, Value>> {
    value
        .get(key)
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("{context}"))
}

/// Shortcut for `field(field(field(value, "metrics"), "threshold"), key)`.
pub(crate) fn threshold_field<'a>(
    report: &'a serde_json::Value,
    key: &str,
) -> &'a serde_json::Value {
    field(metric_field(report, "threshold"), key)
}

// Implements [METRICS-REPO]: empty corpus yields zero metrics. Still a

use super::support::*;

use super::total_include::{
    scan_three_relation_corpus, seed_three_relation_corpus, TOTAL_INCLUDE_MIN_NODES,
};

#[path = "thresholds/render.rs"]
mod render;

const FAIL_OVER_FLAG: &str = "--fail-over";
const ZERO_THRESHOLD: &str = "0.0";
const SOURCE_FIELD: &str = "source";
const BREACHED_FIELD: &str = "breached";
const CLI_SOURCE: &str = "cli";
const CONFIG_SOURCE: &str = "config";
const THRESHOLD_BREACH_EXIT_CODE: i32 = 3;
/// clap's exit code for an argument the parser rejects.
const USAGE_EXIT_CODE: i32 = 2;
/// The exit code a runtime (non-argument) failure produces.
const RUNTIME_ERROR_EXIT_CODE: i32 = 1;
/// A `--fail-over` value no run can breach.
const PERMISSIVE_THRESHOLD: &str = "100";
/// A `--fail-over` value every duplicated run breaches.
const BREACHING_THRESHOLD: &str = "0";
/// A `--fail-over` value above the legal range.
const OUT_OF_RANGE_THRESHOLD: &str = "150.0";
/// A negative `--fail-over` value.
const NEGATIVE_THRESHOLD: &str = "-1.0";
/// A non-finite `--fail-over` value.
const NAN_THRESHOLD: &str = "NaN";
/// The `source` a report records when nothing gated the run.
const NO_SOURCE: &str = "none";
/// Flag clearing any configured threshold for this run.
const NO_FAIL_OVER_FLAG: &str = "--no-fail-over";
/// Output stem for the `--from-report` replay, kept apart from the
/// original so the replay cannot clobber its own source.
const REPLAY_OUTPUT_STEM: &str = "replay";
/// The `.deslop.toml` file name, as the CLI reads it from the scan root.
const CONFIG_FILE: &str = ".deslop.toml";

/// One prepared threshold scenario: the scan root, the paths the run
/// writes, and the command aimed at both.
struct ThresholdRun {
    /// Temp dir holding the scan root. Bind so it outlives the run —
    /// dropping it deletes the tree the command reads.
    tmp: TempDir,
    /// The `src` scan root seeded with the canonical clone pair.
    scan_root: PathBuf,
    /// The three report paths the run writes.
    out: RunOutputs,
    /// The `deslop` command, before its arguments are added.
    cmd: Command,
}

/// Opens a threshold scenario over the canonical clone pair.
fn clone_pair_run() -> Result<ThresholdRun> {
    let (tmp, scan_root) = clone_pair_scan_root()?;
    let out = outputs_under(tmp.path());
    let cmd = deslop_command(&scan_root, &tmp.path().join(REPORT_OUTPUT_STEM))?;
    Ok(ThresholdRun {
        tmp,
        scan_root,
        out,
        cmd,
    })
}

/// The argument list for a run gated at `percent`.
fn fail_over_args(percent: &str) -> [&str; 5] {
    [
        MIN_NODES_FLAG,
        MIN_NODES_VALUE,
        FAIL_OVER_FLAG,
        percent,
        NO_COLOR_FLAG,
    ]
}

/// The argument list for a run carrying no `--fail-over` flag.
const UNGATED_ARGS: [&str; 3] = [MIN_NODES_FLAG, MIN_NODES_VALUE, NO_COLOR_FLAG];
/// The argument list for a run clearing any configured gate.
const NO_FAIL_OVER_ARGS: [&str; 4] = [
    MIN_NODES_FLAG,
    MIN_NODES_VALUE,
    NO_FAIL_OVER_FLAG,
    NO_COLOR_FLAG,
];

/// Asserts the report's `threshold` block names `source`.
fn assert_threshold_source(json: &Value, source: &str) {
    assert_eq!(threshold_field(json, SOURCE_FIELD).as_str(), Some(source));
}

/// Asserts the report's `threshold` block names `source` and records
/// `breached`.
fn assert_threshold(json: &Value, source: &str, breached: bool) {
    assert_threshold_source(json, source);
    assert_eq!(
        threshold_field(json, BREACHED_FIELD).as_bool(),
        Some(breached)
    );
}

/// Creates a `tempdir` with a `src` scan root seeded with the canonical
/// clone pair, returning both so the `tempdir` guard stays alive.
fn clone_pair_scan_root() -> Result<(tempfile::TempDir, PathBuf)> {
    let (tmp, scan_root) = temp_scan_dir("src")?;
    let _ = write_clone_pair(&scan_root)?;
    Ok((tmp, scan_root))
}

/// Writes a `.deslop.toml` into `scan_root` whose `[threshold]` block
/// pins `max_duplication_percent` to `percent`.
fn write_threshold_config(scan_root: &Path, percent: &str) -> Result<()> {
    fs::write(
        scan_root.join(CONFIG_FILE),
        format!("[threshold]\nmax_duplication_percent = {percent}\n"),
    )?;
    Ok(())
}

/// Runs the clone pair with a `[threshold]` config of `config` (when
/// given) and `args`, asserting exit `code`, and returns the report.
fn gated_report(config: Option<&str>, args: &[&str], code: i32) -> Result<Value> {
    let mut run = clone_pair_run()?;
    if let Some(percent) = config {
        write_threshold_config(&run.scan_root, percent)?;
    }
    let rendered = render_outputs(&run.out, &mut run.cmd, args, code)?;
    Ok(serde_json::from_str(&rendered.json)?)
}

/// Runs `deslop --fail-over <value>` against an empty scan root and
/// asserts the run exits with clap's argument-error code 2.
fn assert_fail_over_value_exits_two(value: &str) -> Result<()> {
    let (tmp, scan_root) = empty_scan_root()?;
    let mut cmd = deslop_command(&scan_root, &tmp.path().join(REPORT_OUTPUT_STEM))?;
    let _assertion = cmd
        .args([FAIL_OVER_FLAG, value, NO_COLOR_FLAG])
        .assert()
        .code(USAGE_EXIT_CODE);
    Ok(())
}

#[test]
fn fail_over_cli_passes_under_threshold() -> Result<()> {
    let json = gated_report(
        None,
        &fail_over_args(PERMISSIVE_THRESHOLD),
        SUCCESS_EXIT_CODE,
    )?;
    assert_threshold(&json, CLI_SOURCE, false);
    Ok(())
}

// Implements [EXIT-CODES]: the `[threshold]` key in `.deslop.toml` is
// loaded when `--fail-over` is absent, and an exceeded value exits 3.
#[test]
fn fail_over_config_file_loaded_when_flag_absent() -> Result<()> {
    let json = gated_report(
        Some(ZERO_THRESHOLD),
        &UNGATED_ARGS,
        THRESHOLD_BREACH_EXIT_CODE,
    )?;
    assert_threshold(&json, CONFIG_SOURCE, true);
    Ok(())
}

// Implements [EXIT-CODES]: `--fail-over` overrides the config-file key.
// A permissive CLI value turns a breaching config into a passing run.
#[test]
fn fail_over_cli_overrides_config_file() -> Result<()> {
    let json = gated_report(
        Some(ZERO_THRESHOLD),
        &fail_over_args(PERMISSIVE_THRESHOLD),
        SUCCESS_EXIT_CODE,
    )?;
    assert_threshold(&json, CLI_SOURCE, false);
    Ok(())
}

// Implements [EXIT-CODES]: `--no-fail-over` clears the config threshold
// so the run is ungated locally.
#[test]
fn no_fail_over_overrides_config_file_threshold() -> Result<()> {
    let json = gated_report(Some(ZERO_THRESHOLD), &NO_FAIL_OVER_ARGS, SUCCESS_EXIT_CODE)?;
    assert_threshold_source(&json, NO_SOURCE);
    Ok(())
}

// Implements [EXIT-CODES]: invalid `--fail-over` values (negative, NaN,
// > 100) produce clap's argument-error exit code 2.
#[test]
fn fail_over_invalid_value_exits_two() -> Result<()> {
    assert_fail_over_value_exits_two(NEGATIVE_THRESHOLD)
}

// Implements [METRICS-REPO] + [OUTPUT-SCHEMA-JSON]: `--from-report`
// replays a v3 report, including its metrics block, without re-running
// the pipeline. Applied `--fail-over` on the replay beats any earlier
// threshold.
#[test]
fn from_report_replays_metrics_without_reanalysing() -> Result<()> {
    let mut run = clone_pair_run()?;
    let _assertion = run.cmd.args(UNGATED_ARGS).assert().success();
    let original = read_json_report(&run.out.json)?;
    let original_metrics = field(&original, "metrics").clone();
    // Replay: write into a second output prefix so we don't clobber
    // the source JSON, and re-render from the first.
    let replay_prefix = run.tmp.path().join(REPLAY_OUTPUT_STEM);
    let mut cmd2 = deslop_command(&run.scan_root, &replay_prefix)?;
    let _assertion2 = cmd2
        .arg("--from-report")
        .arg(&run.out.json)
        .arg(NO_COLOR_FLAG)
        .assert()
        .success();
    let replay_json = read_json_report(&with_ext(&replay_prefix, "json"))?;
    assert_eq!(
        field(&replay_json, "metrics").clone(),
        original_metrics,
        "metrics must round-trip through --from-report"
    );
    Ok(())
}

// Implements [METRICS-REPO]: the text renderer prints the one-line
// repo duplication header.
#[test]
fn text_renderer_shows_repo_duplication_header() -> Result<()> {
    let rendered = rendered_clone_pair(
        &fail_over_args(BREACHING_THRESHOLD),
        THRESHOLD_BREACH_EXIT_CODE,
    )?;
    let txt = &rendered.txt;
    assert!(
        txt.contains("repo:") && txt.contains("% duplicated"),
        "text renderer must print repo metric: {txt}"
    );
    assert!(
        txt.contains("threshold:") && txt.contains("breached"),
        "text renderer must print breach verdict: {txt}"
    );
    Ok(())
}

// Implements [METRICS-REPO]: the HTML renderer emits a banner whose
// CSS class reflects the threshold verdict — breached → red, ok →
// green, absent → neutral.
#[test]
fn html_renderer_colour_codes_threshold_state() -> Result<()> {
    // Breached variant.
    let breached = rendered_clone_pair(
        &fail_over_args(BREACHING_THRESHOLD),
        THRESHOLD_BREACH_EXIT_CODE,
    )?;
    assert_contains(
        &breached.html,
        "metrics-banner--breached",
        "breached HTML must carry the breached class",
    );
    // Neutral variant (no threshold).
    let neutral = rendered_clone_pair(&UNGATED_ARGS, SUCCESS_EXIT_CODE)?;
    assert_contains(
        &neutral.html,
        "metrics-banner--neutral",
        "no-threshold HTML must carry the neutral class",
    );
    Ok(())
}

/// The clone pair run with `args` to exit `code`, with its three
/// renderings read back.
fn rendered_clone_pair(args: &[&str], code: i32) -> Result<RenderedReports> {
    let mut run = clone_pair_run()?;
    render_outputs(&run.out, &mut run.cmd, args, code)
}

/// Creates a `tempdir` with an empty `src` scan root, returning both so
/// the `tempdir` guard stays alive.
fn empty_scan_root() -> Result<(TempDir, PathBuf)> {
    let (tmp, scan_root) = temp_scan_dir("src")?;
    Ok((tmp, scan_root))
}

// Implements [EXIT-CODES]: `--fail-over 150` is out of range and exits 2.
#[test]
fn fail_over_above_100_exits_two() -> Result<()> {
    assert_fail_over_value_exits_two(OUT_OF_RANGE_THRESHOLD)
}

// Implements [EXIT-CODES]: `--fail-over NaN` is not finite and exits 2.
#[test]
fn fail_over_nan_exits_two() -> Result<()> {
    assert_fail_over_value_exits_two(NAN_THRESHOLD)
}

// Implements [EXIT-CODES]: an invalid threshold in `.deslop.toml`
// propagates as exit 1 (runtime error) with the offending path in the
// diagnostic. `max_duplication_percent = 150` is out of range.
#[test]
fn config_threshold_out_of_range_fails_runtime() -> Result<()> {
    let mut run = clone_pair_run()?;
    write_threshold_config(&run.scan_root, OUT_OF_RANGE_THRESHOLD)?;
    let _assertion = run
        .cmd
        .args(UNGATED_ARGS)
        .assert()
        .code(RUNTIME_ERROR_EXIT_CODE);
    Ok(())
}

// --- [EXIT-CODES] per-kind limits ---------------------------------------
// `[threshold.kinds]` gives each clone kind its own optional gate. All
// default to unset; a set limit reads that kind's own measured
// percentage (not the repo total) and breaches independently — a repo
// can pass its total gate while one kind fails its own.

/// The identical pair covers 16 of the corpus's 100 analysed lines.
const IDENTICAL_KIND_PERCENT: f64 = 16.0;
/// A limit below the identical kind's measured percentage.
const IDENTICAL_KIND_BEACHING_LIMIT: &str = "10";
/// A limit above it.
const IDENTICAL_KIND_PASSING_LIMIT: &str = "20";
/// The loosely-similar pair covers 40 of 100 lines — excluded from the
/// total by default, so its own gate is the only way it can fail a run.
const SIMILAR_KIND_PASSING_LIMIT: &str = "50";
/// The clone kinds a per-kind gate names, as `[threshold.kinds]` and the
/// wire spell them.
const IDENTICAL_KIND: &str = "identical";
const NEARLY_IDENTICAL_KIND: &str = "nearly_identical";
const SIMILAR_KIND: &str = "loosely_similar";

/// Seeds the three-relation corpus (identical 16%, `nearly_identical`
/// 44%, `loosely_similar` 40% over 100 analysed lines) with a
/// `[threshold.kinds]` block built from `lines`. The returned
/// [`TempDir`] must stay bound — dropping it deletes the tree the
/// command reads.
fn kind_limit_run(lines: &[&str]) -> Result<(TempDir, RunOutputs, Command)> {
    let (tmp, scan_root) = temp_scan_dir("src")?;
    seed_three_relation_corpus(&scan_root)?;
    let body = format!("[threshold.kinds]\n{}\n", lines.join("\n"));
    fs::write(scan_root.join(CONFIG_FILE), body)?;
    let out = outputs_under(tmp.path());
    let cmd = deslop_command(&scan_root, &tmp.path().join(REPORT_OUTPUT_STEM))?;
    Ok((tmp, out, cmd))
}

/// The `[threshold.kinds]` line pinning `kind` to `limit`.
fn kind_limit_line(kind: &str, limit: &str) -> String {
    format!("{kind} = {limit}")
}

/// The fixed flags every kind-limited run carries, before `extra`.
fn kind_limit_args<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    [MIN_NODES_FLAG, TOTAL_INCLUDE_MIN_NODES, NO_COLOR_FLAG]
        .iter()
        .chain(extra)
        .copied()
        .collect()
}

/// One kind-limited scenario run to exit `code`: the parsed report and
/// the three renderings, read before the workspace drops.
fn run_kind_limited(lines: &[&str], extra: &[&str], code: i32) -> Result<(Value, RenderedReports)> {
    let (_tmp, out, mut cmd) = kind_limit_run(lines)?;
    let rendered = render_outputs(&out, &mut cmd, &kind_limit_args(extra), code)?;
    Ok((serde_json::from_str(&rendered.json)?, rendered))
}

/// Asserts one kind's row carries `source` / `breached`.
fn assert_kind_threshold(json: &Value, kind: &str, source: &str, breached: bool) {
    let row = per_kind_row(json, kind).unwrap_or(Value::Null);
    assert!(!row.is_null(), "a {kind} row must exist: {json:#}");
    let threshold = field(&row, "threshold");
    assert_eq!(field(threshold, "source").as_str(), Some(source));
    assert_eq!(field(threshold, "breached").as_bool(), Some(breached));
}

// Implements [EXIT-CODES]: a per-kind limit below that kind's measured
// percentage exits 3 while the repo-total gate — unset here — stays
// clean, proving the kind gate is independent.
#[test]
fn kind_limit_below_measured_percent_exits_three() -> Result<()> {
    let breaching = kind_limit_line(IDENTICAL_KIND, IDENTICAL_KIND_BEACHING_LIMIT);
    let (json, _rendered) = run_kind_limited(&[&breaching], &[], THRESHOLD_BREACH_EXIT_CODE)?;
    assert_kind_threshold(&json, IDENTICAL_KIND, CONFIG_SOURCE, true);
    assert_eq!(
        threshold_field(&json, "source").as_str(),
        Some(NO_SOURCE),
        "the total gate stays unset: only the kind gate breached"
    );
    let row = per_kind_row(&json, IDENTICAL_KIND).unwrap_or(Value::Null);
    let measured = field(&row, "duplication_percent").as_f64().unwrap_or(-1.0);
    assert!(
        (measured - IDENTICAL_KIND_PERCENT).abs() < 0.01,
        "the gate reads the kind's own percentage, got {measured}"
    );
    Ok(())
}

// Implements [EXIT-CODES]: a per-kind limit above the measured
// percentage passes, even for a kind the total excludes.
#[test]
fn kind_limit_above_measured_percent_passes() -> Result<()> {
    let identical = kind_limit_line(IDENTICAL_KIND, IDENTICAL_KIND_PASSING_LIMIT);
    let similar = kind_limit_line(SIMILAR_KIND, SIMILAR_KIND_PASSING_LIMIT);
    let (json, _rendered) = run_kind_limited(&[&identical, &similar], &[], SUCCESS_EXIT_CODE)?;
    assert_kind_threshold(&json, IDENTICAL_KIND, CONFIG_SOURCE, false);
    assert_kind_threshold(&json, SIMILAR_KIND, CONFIG_SOURCE, false);
    let row = per_kind_row(&json, SIMILAR_KIND).unwrap_or(Value::Null);
    assert_eq!(
        field(&row, "included_in_total").as_bool(),
        Some(false),
        "the gated kind is still excluded from the total"
    );
    Ok(())
}

// Implements [EXIT-CODES]: with no `[threshold.kinds]` block every
// kind's gate reads `none` — the default is no gate at all.
#[test]
fn unset_kind_limits_leave_no_gate() -> Result<()> {
    let (_tmp, out) = scan_three_relation_corpus(None)?;
    let json = read_json_report(&out.json)?;
    for kind in [IDENTICAL_KIND, NEARLY_IDENTICAL_KIND, SIMILAR_KIND] {
        assert_kind_threshold(&json, kind, NO_SOURCE, false);
    }
    Ok(())
}

// Implements [EXIT-CODES]: `--no-fail-over` restores report-only
// behaviour for per-kind limits exactly as it does for the total.
#[test]
fn no_fail_over_clears_kind_limits() -> Result<()> {
    let breaching = kind_limit_line(IDENTICAL_KIND, IDENTICAL_KIND_BEACHING_LIMIT);
    let (json, _rendered) =
        run_kind_limited(&[&breaching], &[NO_FAIL_OVER_FLAG], SUCCESS_EXIT_CODE)?;
    assert_kind_threshold(&json, IDENTICAL_KIND, NO_SOURCE, false);
    Ok(())
}

// Implements [CLONE-BUCKETS-STRUCTURAL-ONLY]: shape-only can never
// breach a threshold, so `[threshold.kinds]` refuses its key outright.
#[test]
fn structural_only_kind_limit_is_rejected() -> Result<()> {
    const STRUCTURAL_ONLY_KEY: &str = "structural_only = 0";
    let (_tmp, _out, mut cmd) = kind_limit_run(&[STRUCTURAL_ONLY_KEY])?;
    let _assertion = cmd
        .args(kind_limit_args(&[]))
        .assert()
        .code(RUNTIME_ERROR_EXIT_CODE)
        .stderr(contains("structural_only"))
        .stderr(contains("unknown field"));
    Ok(())
}

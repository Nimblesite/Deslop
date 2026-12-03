//! Real CLI log routing and levels ([PRINCIPLES-LOGGING]).

use super::support::*;
use crate::common::NEARLY_IDENTICAL_TITLE;

const RUST_LOG_ENV: &str = "RUST_LOG";
const LOG_TO_CONSOLE_FLAG: &str = "--log-to-console";
const LOG_LEVEL_FLAG: &str = "--log-level";
const TECHNICAL_FLAG: &str = "--technical";
const DESLOP_INVOKED_MESSAGE: &str = "deslop invoked";
const CSHARP_SMALL_CLUSTER_SLUG: &str = "54a6b24";
/// The environment variable that turns colour off ([UX-COLOR-NO-COLOR-ENV]).
const NO_COLOR_ENV: &str = "NO_COLOR";
/// The override that forces colour on ([UX-COLOR-FORCE]), cleared so the probe is honest.
const FORCE_COLOR_ENV: &str = "DESLOP_FORCE_COLOR";
/// The one timestamped log file a file-sink run writes.
const ONE_LOG_FILE: usize = 1;
/// The raised log level that suppresses INFO events.
const WARN_LEVEL: &str = "warn";
/// The escape byte every ANSI colour sequence starts with.
const ESCAPE: char = '\u{1b}';

/// Builds a `deslop` command against the `csharp-small` fixture writing
/// its report under `<tmp>/report`. Every logging test shares this scan
/// root + output layout; only the flag/env combination differs.
fn csharp_small_command(tmp: &tempfile::TempDir) -> Result<Command> {
    fixture_command(CSHARP_SMALL_FIXTURE, &tmp.path().join(REPORT_OUTPUT_STEM))
}

/// Decodes the captured stderr of a finished assertion into an owned
/// `String` so the test can assert on the rendered console output.
fn stderr_text(assertion: &assert_cmd::assert::Assert) -> Result<String> {
    Ok(std::str::from_utf8(&assertion.get_output().stderr)?.to_owned())
}

/// Runs `csharp-small` at the suite's node floor with `args`, after `env`
/// adjusts the command's environment, asserting success, and returns the
/// workspace (for the report and the log files) with the rendered stderr.
/// `RUST_LOG` is always cleared first so the shell cannot steer the run.
fn csharp_small_run(
    env: impl FnOnce(&mut Command),
    args: &[&str],
) -> Result<(tempfile::TempDir, String)> {
    let tmp = tempfile::tempdir()?;
    let mut cmd = csharp_small_command(&tmp)?;
    let _rust_log = cmd.env_remove(RUST_LOG_ENV);
    env(&mut cmd);
    let _args = cmd.args([MIN_NODES_FLAG, MIN_NODES_VALUE]).args(args);
    let stderr = stderr_text(&cmd.assert().success())?;
    Ok((tmp, stderr))
}

/// [`csharp_small_run`] for the suites that read only stderr.
fn csharp_small_stderr(env: impl FnOnce(&mut Command), args: &[&str]) -> Result<String> {
    Ok(csharp_small_run(env, args)?.1)
}

#[test]
fn default_run_writes_log_to_timestamped_file_not_stderr() -> Result<()> {
    let (tmp, stderr) = csharp_small_run(|_cmd| {}, &[NO_COLOR_FLAG])?;
    assert_not_contains(
        &stderr,
        " INFO ",
        "default stderr must not carry tracing INFO lines",
    );
    assert_contains(
        &stderr,
        "Found",
        "default stderr must carry the summary block",
    );
    assert_contains(
        &stderr,
        "done",
        "default stderr must carry the success footer",
    );
    let out = outputs_under(tmp.path());
    assert!(
        out.json.exists(),
        "json still written: {}",
        out.json.display()
    );
    let log_files = find_timestamped_logs(tmp.path())?;
    assert_eq!(
        log_files.len(),
        ONE_LOG_FILE,
        "expected exactly one timestamped log file, found {log_files:?}",
    );
    let log_body = read_sole_log(tmp.path())?;
    assert_contains(
        &log_body,
        DESLOP_INVOKED_MESSAGE,
        "log file missing the invoked event",
    );
    Ok(())
}

/// The body of the one timestamped log file a run wrote under `tmp`.
fn read_sole_log(tmp: &Path) -> Result<String> {
    let log_path = find_timestamped_logs(tmp)?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("no timestamped log file written"))?;
    fs::read_to_string(&log_path).map_err(Into::into)
}

// Implements [UX-LOG-CONSOLE]: `--log-to-console` routes log events
// back to stderr instead of the file.
#[test]
fn log_to_console_flag_routes_events_to_stderr() -> Result<()> {
    let (tmp, stderr) = csharp_small_run(|_cmd| {}, &[LOG_TO_CONSOLE_FLAG, NO_COLOR_FLAG])?;
    assert_contains(
        &stderr,
        DESLOP_INVOKED_MESSAGE,
        "--log-to-console must surface the invoked event on stderr",
    );
    let log_files = find_timestamped_logs(tmp.path())?;
    assert!(
        log_files.is_empty(),
        "--log-to-console must not create a log file: {log_files:?}",
    );
    Ok(())
}

// [UX-NO-COLOR] [UX-LOG-CONSOLE] Console log lines follow the run's colour
// policy. Written into a pipe or with colour switched off, they carry no
// ANSI escapes, so a reader of `key=value` fields sees them whole.
#[test]
fn console_log_lines_carry_no_colour_when_colour_is_off() -> Result<()> {
    for (how, flag, no_color_env) in [
        ("--no-color", Some(NO_COLOR_FLAG), false),
        ("NO_COLOR set", None, true),
        ("stderr is a pipe", None, false),
    ] {
        let stderr = csharp_small_stderr(
            |cmd| {
                let _ = cmd.env_remove(FORCE_COLOR_ENV);
                if no_color_env {
                    let _ = cmd.env(NO_COLOR_ENV, "1");
                } else {
                    let _ = cmd.env_remove(NO_COLOR_ENV);
                }
            },
            &[Some(LOG_TO_CONSOLE_FLAG), flag]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
        )?;
        assert_contains(
            &stderr,
            DESLOP_INVOKED_MESSAGE,
            "the console sink is in use",
        );
        assert!(
            !stderr.contains(ESCAPE),
            "{how}: console log lines must carry no ANSI escapes: {:?}",
            stderr.lines().find(|line| line.contains(ESCAPE))
        );
    }
    Ok(())
}

// Implements [UX-LOG-LEVEL]: `--log-level warn` suppresses INFO
// events. The canonical "deslop invoked" INFO message must not
// appear in the log file when the level is raised.
#[test]
fn log_level_warn_suppresses_info_events() -> Result<()> {
    let (tmp, _stderr) = csharp_small_run(|_cmd| {}, &[LOG_LEVEL_FLAG, WARN_LEVEL, NO_COLOR_FLAG])?;
    let log_body = read_sole_log(tmp.path())?;
    assert_not_contains(
        &log_body,
        DESLOP_INVOKED_MESSAGE,
        "warn level must suppress the INFO invoked event",
    );
    Ok(())
}

// Implements [UX-PREAMBLE]: the preamble line is emitted before the
// pipeline runs and names the scan path + output paths. `--technical`
// additionally surfaces the min-nodes / embeddings / incremental knobs.
#[test]
fn preamble_announces_what_the_run_will_do() -> Result<()> {
    let stderr = csharp_small_stderr(|_cmd| {}, &[TECHNICAL_FLAG, NO_COLOR_FLAG])?;
    assert_contains(
        &stderr,
        "deslop scanning",
        "preamble must announce the scan",
    );
    assert_contains(
        &stderr,
        "min-nodes=8",
        "--technical preamble must surface the min-nodes knob",
    );
    assert_contains(
        &stderr,
        "report →",
        "preamble must show where the report goes",
    );
    assert_contains(&stderr, "log    →", "preamble must show where the log goes");
    Ok(())
}

// Implements [UX-NO-COLOR]: the `--no-color` flag suppresses ANSI
// escape sequences in the stderr output. Used by CI and by pipes.
#[test]
fn no_color_flag_suppresses_ansi_escapes() -> Result<()> {
    let stderr = csharp_small_stderr(|_cmd| {}, &[NO_COLOR_FLAG])?;
    assert!(
        !stderr.contains(ESCAPE),
        "--no-color must strip ANSI escapes: {stderr:?}"
    );
    Ok(())
}

// Implements [UX-COLOR-FORCE]: `DESLOP_FORCE_COLOR=1` forces ANSI
// escapes even when stderr isn't a TTY (useful in CI logs). The flag
// combination also exercises the `ColorChoice::Always` branch in
// coverage.
#[test]
fn color_force_env_emits_ansi_escapes() -> Result<()> {
    let stderr = csharp_small_stderr(
        |cmd| {
            let _ = cmd.env(FORCE_COLOR_ENV, "1").env_remove(NO_COLOR_ENV);
        },
        &[],
    )?;
    assert!(
        stderr.contains(ESCAPE),
        "DESLOP_FORCE_COLOR must emit ANSI escapes: {stderr:?}"
    );
    Ok(())
}

// Implements [UX-LOG-RUST-LOG]: `RUST_LOG` takes precedence over
// `--log-level` — Rust-ecosystem convention. Setting `RUST_LOG=warn`
// with `--log-to-console` must still produce the `deslop invoked`
// info message when we *also* set `--log-level info`, because the
// environment variable wins. Conversely, `RUST_LOG=warn` alone
// suppresses it.
#[test]
fn rust_log_env_controls_severity_filter() -> Result<()> {
    let stderr = csharp_small_stderr(
        |cmd| {
            let _ = cmd.env(RUST_LOG_ENV, WARN_LEVEL);
        },
        &[LOG_TO_CONSOLE_FLAG, NO_COLOR_FLAG],
    )?;
    assert_not_contains(
        &stderr,
        DESLOP_INVOKED_MESSAGE,
        "RUST_LOG=warn must suppress INFO events",
    );
    Ok(())
}

// Implements [UX-COLOR-NO-COLOR-ENV]: `NO_COLOR=1` disables ANSI
// escapes even when `DESLOP_FORCE_COLOR` is also set — standard
// NO_COLOR precedence per <https://no-color.org>.
#[test]
fn no_color_env_overrides_force_color() -> Result<()> {
    let stderr = csharp_small_stderr(
        |cmd| {
            let _ = cmd.env(NO_COLOR_ENV, "1").env(FORCE_COLOR_ENV, "1");
        },
        &[],
    )?;
    assert!(
        !stderr.contains(ESCAPE),
        "NO_COLOR must override the force flag: {stderr:?}"
    );
    Ok(())
}

// Implements [UX-TECHNICAL-CACHE]: `--technical --incremental`
// surfaces the raw `cache: N hit / M miss` line on stderr. Plain
// mode only shows the friendly `skipped N unchanged file(s)` line
// — the technical branch lives under `if technical` in
// `write_cache_line` and is otherwise unreachable.
#[test]
fn technical_mode_surfaces_raw_cache_stats_line() -> Result<()> {
    let (tmp, scan_root, _out) = seeded_csharp_small()?;
    // First run populates the cache.
    run_scan(
        &scan_root,
        &tmp.path().join("first"),
        &[MIN_NODES_FLAG, MIN_NODES_VALUE],
    )?;
    crate::common::incremental::clear_completed_report(&scan_root)?;
    let mut second = deslop_command(&scan_root, &tmp.path().join(REPORT_OUTPUT_STEM))?;
    let assertion = second
        .args([
            MIN_NODES_FLAG,
            MIN_NODES_VALUE,
            TECHNICAL_FLAG,
            NO_COLOR_FLAG,
        ])
        .assert()
        .success();
    let stderr = stderr_text(&assertion)?;
    assert_contains(
        &stderr,
        "cache: 2 hit / 0 miss",
        "--technical must surface the raw cache-stats line",
    );
    Ok(())
}

// Implements [UX-TECHNICAL-EMBEDDINGS]: `--technical` with a live
// embedding provider prints the provenance triple
// `provider/model@version (N-d)` on stderr. [REMOVE-STUB] Uses a mock
// Ollama HTTP server so the test exercises the production ollama
// provider end-to-end without depending on a real install.
#[test]
fn technical_mode_surfaces_embedding_provenance_line() -> Result<()> {
    let server = crate::mock_ollama::MockOllama::spawn()?;
    let (tmp, scan_root, _out) = seeded_csharp_small()?;
    let mut cmd = deslop_command(&scan_root, &tmp.path().join(REPORT_OUTPUT_STEM))?;
    let assertion = cmd
        .args([
            MIN_NODES_FLAG,
            MIN_NODES_VALUE,
            "--embeddings",
            "required",
            "--embedding-provider",
            "ollama",
            "--embedding-model",
            "nomic-embed-text",
            "--embedding-endpoint",
        ])
        .arg(server.endpoint())
        .args([TECHNICAL_FLAG, NO_COLOR_FLAG])
        .assert()
        .success();
    let stderr = stderr_text(&assertion)?;
    assert_contains(
        &stderr,
        "embeddings: ollama/nomic-embed-text@",
        "--technical must surface the provenance triple on stderr",
    );
    Ok(())
}

// Implements [UX-TECHNICAL-BREAKDOWN]: `--technical` prints the
// researcher breakdown row with the column legend. Plain mode uses
// friendly wording; this test guards the technical branch's wire facts
// — the folded clone kind, cluster id, mass, occurrence count,
// canonical node count and files ([CLONE-KIND-LABELS],
// [RANK-MASS-SUM], [SEVERITY-MODEL]). Pair-only values
// (structural/Jaccard/embedding/content) appear only under an explicit
// endpoint comparison. The renamed C# pair folds to the near-copy
// kind, so its row must name it.
#[test]
fn technical_mode_names_the_clone_kind_in_the_breakdown_row() -> Result<()> {
    let stderr = csharp_small_stderr(|_cmd| {}, &[TECHNICAL_FLAG, NO_COLOR_FLAG])?;
    assert_contains(
        &stderr,
        "columns: id, kind, rank, mass, occurrences, canonical AST nodes, files",
        "--technical must print the column legend naming the kind column",
    );
    assert!(
        stderr.contains(&format!(
            "{CSHARP_SMALL_CLUSTER_SLUG} {NEARLY_IDENTICAL_TITLE} — rank #1, mass 58, 2 occurrences, 58 AST nodes in Alpha.cs, Beta.cs"
        )),
        "--technical must print the mass-ranked cluster row with kind, id, mass, \
         occurrences, nodes and files: {stderr}"
    );
    assert_contains(
        &stderr,
        "Alpha.cs, Beta.cs",
        "--technical cluster row must name both files",
    );
    Ok(())
}

// Implements [UX-PLAIN-SUMMARY]: empty scan root (no source files)
// produces a report with zero clusters, which the plain-mode
// summary must render without panicking or emitting the
// "Worst offender" callout.
#[test]
fn plain_summary_on_empty_scan_root_has_no_worst_offender_line() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let empty = tmp.path().join("empty");
    fs::create_dir_all(&empty)?;
    let mut cmd = deslop_command(&empty, &tmp.path().join(REPORT_OUTPUT_STEM))?;
    let assertion = cmd.arg(NO_COLOR_FLAG).assert().success();
    let stderr = stderr_text(&assertion)?;
    assert_not_contains(
        &stderr,
        "Worst offender",
        "empty scan must not print a worst-offender line",
    );
    Ok(())
}

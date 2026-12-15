use super::support::*;

/// Returns the command scanning the `csharp-small` fixture with
/// `--config <tmp>/<file_name>`, writing `body` there first when `Some`
/// — an absent file is what the missing-config path needs. Reports land
/// at `<tmp>/report.*`; the caller adds its flags and asserts.
fn config_command(tmp: &Path, file_name: &str, body: Option<&str>) -> Result<Command> {
    let config = tmp.join(file_name);
    if let Some(body) = body {
        fs::write(&config, body)?;
    }
    let mut cmd = fixture_command("csharp-small", &tmp.join("report"))?;
    let _cmd = cmd.arg("--config").arg(&config);
    Ok(cmd)
}

/// Runs [`config_command`] with `config_body` at `--min-nodes 8`,
/// asserts success, and returns the JSON report body — the
/// `--config`-driven scenarios differ only in the TOML they supply.
fn run_with_config(config_body: &str) -> Result<String> {
    let tmp = tempfile::tempdir()?;
    let mut cmd = config_command(tmp.path(), "deslop.toml", Some(config_body))?;
    let _assertion = cmd.args(["--min-nodes", "8"]).assert().success();
    Ok(fs::read_to_string(outputs_under(tmp.path()).json)?)
}

/// The scan root [`seeded_scan_command`] materialises under `tmp`.
fn scan_root_under(tmp: &Path) -> PathBuf {
    tmp.join("scan-root")
}

/// Copies `csharp-small` fixture files into `scan_root`: each
/// `(directory, file name)` pair lands at
/// `<scan_root>/<directory>/<file name>`, an empty directory meaning
/// the scan root itself.
fn place_fixture_files(scan_root: &Path, placements: &[(&str, &str)]) -> Result<()> {
    placements.iter().try_for_each(|&(directory, file_name)| {
        let target = scan_root.join(directory);
        fs::create_dir_all(&target)?;
        let source = fixture("csharp-small").join(file_name);
        let _bytes = fs::copy(source, target.join(file_name))?;
        Ok(())
    })
}

/// Seeds [`scan_root_under`] with `placements` and, when `config_body`
/// is `Some`, a `.deslop.toml` holding it — the default config filename
/// the pipeline discovers without `--config`. Returns the command
/// scanning that root at `--min-nodes 8`, reporting to `<tmp>/report.*`.
fn seeded_scan_command(
    tmp: &Path,
    placements: &[(&str, &str)],
    config_body: Option<&str>,
) -> Result<Command> {
    let scan_root = scan_root_under(tmp);
    fs::create_dir_all(&scan_root)?;
    place_fixture_files(&scan_root, placements)?;
    if let Some(body) = config_body {
        fs::write(scan_root.join(".deslop.toml"), body)?;
    }
    let mut cmd = deslop_command(&scan_root, &tmp.join("report"))?;
    let _cmd = cmd.args(["--min-nodes", "8"]);
    Ok(cmd)
}

/// A seeded scan of `placements` under `config_body` (when given), run to
/// success: the workspace (bind it) with the parsed JSON report.
fn seeded_report(
    placements: &[(&str, &str)],
    config_body: Option<&str>,
) -> Result<(TempDir, Value)> {
    let tmp = tempfile::tempdir()?;
    let _assertion = seeded_scan_command(tmp.path(), placements, config_body)?
        .assert()
        .success();
    let report = read_json_report(&outputs_under(tmp.path()).json)?;
    Ok((tmp, report))
}

/// The `hidden` flag of the last occurrence, across every cluster,
/// whose path ends with `suffix`; `None` when no occurrence matches.
/// A later match overwrites an earlier one, so the fold keeps the last.
fn hidden_flag_for(report: &Value, suffix: &str) -> Option<bool> {
    field(report, "clusters")
        .as_array()?
        .iter()
        .flat_map(|cluster| {
            field(cluster, "occurrences")
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter(|occurrence| {
            field(occurrence, "path")
                .as_str()
                .is_some_and(|path| path.ends_with(suffix))
        })
        .fold(None, |_earlier, occurrence| {
            Some(field(occurrence, "hidden").as_bool().unwrap_or(false))
        })
}

#[test]
fn exclude_pattern_drops_file_from_discovery() -> Result<()> {
    let json = run_with_config("[defaults]\nexclude = [\"**/Beta.cs\"]\n")?;
    assert_contains(
        &json,
        "\"files_analysed\": 1",
        "exclude should drop Beta.cs, leaving one file",
    );
    assert_not_contains(&json, "Beta.cs", "Beta.cs must not appear when excluded");
    Ok(())
}

// Implements [EXCLUSION-CONFIG] `report_hide` keeps the cluster visible
// when a non-hidden member duplicates hidden code — the "regular code
// duplicates generated code" scenario. The cluster survives, with the
// hidden member flagged.
#[test]
fn report_hide_keeps_mixed_cluster_and_flags_hidden_occurrence() -> Result<()> {
    let json = run_with_config("[defaults]\nreport_hide = [\"**/Beta.cs\"]\n")?;
    assert_contains(
        &json,
        "\"files_analysed\": 2",
        "report_hide must still analyse the file",
    );
    assert!(json.contains("Alpha.cs"));
    assert!(json.contains("Beta.cs"));
    assert_contains(
        &json,
        "\"hidden\": true",
        "hidden occurrence must be flagged",
    );
    Ok(())
}

/// The label every report puts on an occurrence `report_hide` matched.
const HIDDEN_LABEL: &str = "(hidden by your config)";

/// The terminal summary names the files behind its count: the visible one
/// by name, the hidden one only as left out, in both lines that list files.
fn assert_summary_counts_only_visible_files(summary: &str) {
    let rows: Vec<&str> = summary
        .lines()
        .filter(|line| line.contains("1 occurrences") && line.contains(" in "))
        .collect();
    assert_eq!(
        rows.len(),
        2,
        "highest-mass line and finding row: {summary}"
    );
    for row in rows {
        assert!(
            row.ends_with("Alpha.cs (+1 hidden by your config)"),
            "one visible occurrence is one named file: {row}"
        );
        assert!(
            !row.contains("Beta.cs"),
            "the hidden file is not counted: {row}"
        );
    }
}

// Implements [EXCLUSION-CONFIG] in the text report (GH #659): the header
// counts visible occurrences only, so a listed hidden occurrence must say
// it is hidden or the block contradicts its own header.
#[test]
fn text_report_labels_the_hidden_occurrence_its_header_does_not_count() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut cmd = config_command(
        tmp.path(),
        "deslop.toml",
        Some("[defaults]\nreport_hide = [\"**/Beta.cs\"]\n"),
    )?;
    let assertion = cmd.args(["--min-nodes", "8"]).assert().success();
    assert_summary_counts_only_visible_files(&String::from_utf8_lossy(
        &assertion.get_output().stderr,
    ));
    let text = fs::read_to_string(outputs_under(tmp.path()).txt)?;
    let block: Vec<&str> = text
        .lines()
        .skip_while(|line| !line.contains(" occurrences=1 "))
        .take(3)
        .collect();
    assert!(
        block.first().is_some_and(|header| header.contains("mass=")),
        "the mixed cluster's header counts its one visible occurrence:\n{text}"
    );
    let rows: Vec<&str> = block.iter().skip(1).copied().collect();
    let alpha = rows.iter().find(|row| row.contains("Alpha.cs"));
    let beta = rows.iter().find(|row| row.contains("Beta.cs"));
    assert!(
        alpha.is_some_and(|row| !row.contains(HIDDEN_LABEL)),
        "the visible Alpha.cs row carries no hidden label: {rows:?}"
    );
    assert!(
        beta.is_some_and(|row| row.ends_with(HIDDEN_LABEL)),
        "the hidden Beta.cs row says it is hidden: {rows:?}"
    );
    Ok(())
}

// Implements [EXCLUSION-CONFIG] per-language overlay: a
// `[language.csharp]` section adds to `[defaults]` without replacing
// it. Here we only set a per-language `report_hide` so the default
// section stays empty — proves the overlay matcher path.
#[test]
fn report_hide_per_language_overlay_flags_csharp_only() -> Result<()> {
    let json = run_with_config("[language.csharp]\nreport_hide = [\"**/Beta.cs\"]\n")?;
    assert!(json.contains("\"files_analysed\": 2"));
    assert!(json.contains("\"hidden\": true"));
    Ok(())
}

// Implements [EXCLUSION-CONFIG] per-language `exclude` overlay: the
// Python rules should not affect a C# file.
#[test]
fn exclude_per_language_overlay_scoped_to_its_language() -> Result<()> {
    let json = run_with_config(
        "[language.python]\nexclude = [\"**/*.py\"]\n\n[language.csharp]\nexclude = [\"**/Beta.cs\"]\n",
    )?;
    assert!(json.contains("\"files_analysed\": 1"));
    assert!(!json.contains("Beta.cs"));
    Ok(())
}

// Implements [EXCLUSION-CONFIG] default filename discovery: when no
// `--config` is passed, the pipeline picks up
// `<scan_root>/.deslop.toml` automatically.
#[test]
fn default_config_file_in_scan_root_is_loaded() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut cmd = seeded_scan_command(
        tmp.path(),
        &[("", "Alpha.cs"), ("", "Beta.cs")],
        Some("[defaults]\nexclude = [\"**/Beta.cs\"]\n"),
    )?;
    let _assertion = cmd.assert().success();
    let json = fs::read_to_string(outputs_under(tmp.path()).json)?;
    assert!(json.contains("\"files_analysed\": 1"));
    Ok(())
}

// Implements [PIPELINE-DISCOVER-FILES]: files without an extension
// (e.g. `Makefile`) are skipped silently — the discovery walker
// has no language plug-in to hand them to. Covers the
// `lowercase_extension -> None` branch in the discovery loop.
#[test]
fn files_without_extensions_are_skipped_silently() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut cmd = seeded_scan_command(tmp.path(), &[("", "Alpha.cs")], None)?;
    let scan_root = scan_root_under(tmp.path());
    fs::write(scan_root.join("Makefile"), "all:\n\techo hi\n")?;
    fs::write(scan_root.join("README"), "nothing to see here\n")?;
    let _assertion = cmd.assert().success();
    let json = report_json_text(&tmp)?;
    assert_contains(
        &json,
        "\"files_analysed\": 1",
        "Makefile / README must be filtered before the language dispatch",
    );
    Ok(())
}

// Implements [EXCLUSION-CONFIG] missing-config error path: pointing
// `--config` at a path that doesn't exist must surface the IO error
// via the CLI error footer, not silently fall back to an empty
// config.
#[test]
fn missing_config_file_reports_error() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut cmd = config_command(tmp.path(), "does-not-exist.toml", None)?;
    let _assertion = cmd
        .arg("--no-color")
        .assert()
        .failure()
        .stderr(contains("failed"));
    Ok(())
}

// Implements [EXCLUSION-CONFIG] invalid-pattern error path: an
// ill-formed gitignore pattern (here `[unclosed`) must fail the
// config compile step, not crash.
#[test]
fn invalid_exclude_pattern_reports_error() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let body = "[defaults]\nexclude = [\"[unclosed\"]\n";
    let mut cmd = config_command(tmp.path(), "deslop.toml", Some(body))?;
    let _assertion = cmd
        .arg("--no-color")
        .assert()
        .failure()
        .stderr(contains("failed"));
    Ok(())
}

// Implements [EXCLUSION-CONFIG] error reporting: a malformed TOML file
// must exit non-zero with the upstream parse error surfaced.
#[test]
fn malformed_config_file_reports_error() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut cmd = config_command(tmp.path(), "deslop.toml", Some("not valid toml = = =\n"))?;
    let _assertion = cmd
        .arg("--no-color")
        .assert()
        .failure()
        .stderr(contains("failed to parse exclusion config"))
        .stderr(contains("failed"));
    Ok(())
}

// Implements [EXCLUSION-CONFIG] (#138): `.deslop.toml` patterns are
// scan-root-relative, not absolute. A pattern `subdir/**` (no `**/`
// prefix) must hide files at `<scan_root>/subdir/...`. The bundled
// CLI in Basilisk failed because `GitignoreBuilder::new("/")` rooted
// every matcher at `/` and matched against absolute paths.
/// The placements the scan-root-relative pattern scenarios share: one
/// file under a nested directory, one under `src`.
const NESTED_AND_SRC: [(&str, &str); 2] = [("benchmarks/fixtures", "Alpha.cs"), ("src", "Beta.cs")];

#[test]
fn report_hide_pattern_is_scan_root_relative() -> Result<()> {
    let (_tmp, report) = seeded_report(
        &NESTED_AND_SRC,
        Some("[defaults]\nreport_hide = [\"benchmarks/fixtures/**\"]\n"),
    )?;
    assert_eq!(
        hidden_flag_for(&report, "Alpha.cs"),
        Some(true),
        "scan-root-relative pattern `benchmarks/fixtures/**` must hide Alpha.cs at <scan_root>/benchmarks/fixtures/Alpha.cs",
    );
    assert_eq!(
        hidden_flag_for(&report, "Beta.cs"),
        Some(false),
        "Beta.cs at <scan_root>/src/Beta.cs must remain visible",
    );
    Ok(())
}

// Implements [EXCLUSION-CONFIG] (#138): the same scan-root-relative
// rule applies to `exclude`. A pattern `subdir/**` must drop files
// at `<scan_root>/subdir/...` from discovery without requiring a
// `**/` prefix.
#[test]
fn exclude_pattern_is_scan_root_relative() -> Result<()> {
    let (tmp, _report) = seeded_report(
        &NESTED_AND_SRC,
        Some("[defaults]\nexclude = [\"benchmarks/fixtures/**\"]\n"),
    )?;
    let body = report_json_text(&tmp)?;
    assert_contains(&body, "\"files_analysed\": 1", "scan-root-relative `exclude` pattern must drop benchmarks/fixtures/Alpha.cs and leave only Beta.cs analysed");
    assert_not_contains(
        &body,
        "benchmarks/fixtures/Alpha.cs",
        "Alpha.cs under benchmarks/fixtures must not appear in the report",
    );
    Ok(())
}

// [EXCLUSION-CONFIG] A directory exclusion applies to nested files, even
// when a later rule names one file inside the excluded directory.
#[test]
fn trailing_slash_patterns_apply_to_directory_contents() -> Result<()> {
    const FILES: [(&str, &str); 2] = [("sample-data/deep", "Alpha.cs"), ("src", "Beta.cs")];
    for config in [
        "[defaults]\nexclude = [\"/sample-data/\", \"!/sample-data/deep/Alpha.cs\"]\n",
        "[language.csharp]\nexclude = [\"/sample-data/\"]\n",
    ] {
        let (_tmp, report) = seeded_report(&FILES, Some(config))?;
        assert_eq!(
            field(&report, "files_analysed").as_u64(),
            Some(1),
            "{config}: {report}"
        );
        assert!(field(&report, "clusters")
            .as_array()
            .is_some_and(Vec::is_empty));
        assert_eq!(
            report
                .pointer("/metrics/per_file/0/path")
                .and_then(Value::as_str)
                .map(Path::new),
            Some(Path::new("src/Beta.cs"))
        );
    }
    let (_tmp, report) = seeded_report(
        &FILES,
        Some("[defaults]\nreport_hide = [\"/sample-data/\"]\n"),
    )?;
    assert_eq!(field(&report, "files_analysed").as_u64(), Some(2));
    assert_eq!(hidden_flag_for(&report, "Alpha.cs"), Some(true));
    assert_eq!(hidden_flag_for(&report, "Beta.cs"), Some(false));
    Ok(())
}

// Implements [OUTPUT-DIR]: running without `--output` writes
// `.deslop/deslop-report.{json,txt,html}` under the *scan root* — not
// the working directory — so the CLI, LSP, and MCP all address one
// location per workspace. Logs go to `.deslop/logs/`, and the cache to
// `.deslop/cache/`, so `.deslop/` is the single directory a user has to
// gitignore. The command runs from a separate working directory to
// prove the outputs follow the scan root rather than the CWD.
#[test]
fn default_output_written_to_deslop_dir_under_scan_root() -> Result<()> {
    let (tmp, scan_root) = seeded_fixture_root("csharp-small")?;
    let cwd = tmp.path().join("elsewhere");
    fs::create_dir_all(&cwd)?;
    let mut cmd = Command::cargo_bin("deslop")?;
    let _assertion = cmd
        .current_dir(&cwd)
        .arg(&scan_root)
        .args(["--min-nodes", "8"])
        .assert()
        .success();
    let output_dir = scan_root.join(".deslop");
    assert!(output_dir.join("deslop-report.json").exists());
    assert!(output_dir.join("deslop-report.txt").exists());
    assert!(output_dir.join("deslop-report.html").exists());
    assert_eq!(
        find_timestamped_logs(&output_dir)?.len(),
        1,
        "the run's log belongs in .deslop/logs/, not loose in .deslop/",
    );
    assert!(
        output_dir.join("cache").join("fingerprints").is_dir(),
        "--incremental must cache under .deslop/cache/, not a sibling .deslop-cache/",
    );
    assert!(
        !scan_root.join(".deslop-cache").exists(),
        "the pre-[OUTPUT-DIR] cache directory must no longer be written",
    );
    for stray in [
        "deslop-report.json",
        "deslop-report.txt",
        "deslop-report.html",
    ] {
        assert!(
            !cwd.join(stray).exists(),
            "{stray} must not be dropped in the working directory",
        );
    }
    Ok(())
}

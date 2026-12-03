//! Replay preserves the measured include set and resolves current gates.

use super::super::{
    support::*,
    total_include::{seed_three_relation_corpus, TOTAL_INCLUDE_MIN_NODES},
};

const ALL_KINDS: [&str; 4] = [
    "identical",
    "nearly_identical",
    "loosely_similar",
    "same_behavior",
];
const ALL_CONFIG: &str = "[total]\ninclude = [\"identical\", \"nearly_identical\", \"loosely_similar\", \"same_behavior\"]\n";
const CONFIG_FILE: &str = ".deslop.toml";
const REPLAY_STEM: &str = "replay";
const SOURCE_FILE: &str = "source.json";
const REPLAY_FLAG: &str = "--from-report";
const BREACH_CODE: i32 = 3;
const PASS_CODE: i32 = 0;
const KIND_LOC: u64 = 16;
const CONFIG_GATE: &str = "[threshold.kinds]\nidentical = 15\n";
const PASSING_GATE: &str = "[threshold.kinds]\nidentical = 17\n";
const USAGE_CODE: i32 = 2;
const RESCAN_REMEDY: &str = "Re-scan to write a fresh report";
const MISSING_CONFIG: &str = "missing.toml";
const NO_GATES_FLAG: &str = "--no-fail-over";
const CONFIG_FLAG: &str = "--config";
const SPLIT_BY_LANGUAGE_FLAG: &str = "--split-by-language";

fn measured_report(scan: &Path, output: &Path, config: &str) -> Result<Value> {
    seed_three_relation_corpus(scan)?;
    fs::write(scan.join(CONFIG_FILE), config)?;
    run_scan(scan, output, &[MIN_NODES_FLAG, TOTAL_INCLUDE_MIN_NODES])?;
    read_json_report(&with_ext(output, "json"))
}

/// A fresh workspace whose scan root holds the three-relation corpus
/// under `ALL_CONFIG`, measured once already: the opening of every
/// replay journey. Returns the workspace, the scan root and the report.
fn measured_with_all_kinds() -> Result<(TempDir, PathBuf, Value)> {
    let (tmp, scan) = temp_scan_dir("src")?;
    let original = measured_report(&scan, &tmp.path().join(REPORT_OUTPUT_STEM), ALL_CONFIG)?;
    Ok((tmp, scan, original))
}

/// Removes `keys` from the report's `metrics` object, erroring when the
/// object is absent so a stripped report is never a silently-intact one.
fn remove_metrics(report: &mut Value, keys: &[&str]) -> Result<()> {
    let metrics = report
        .get_mut("metrics")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| anyhow::anyhow!("metrics object missing"))?;
    for key in keys {
        let _removed = metrics.remove(*key);
    }
    Ok(())
}

/// Stages `source` beside `output` and runs `--from-report` over it.
fn replay_assert(scan: &Path, output: &Path, source: &Value) -> Result<assert_cmd::assert::Assert> {
    let source_path = output.with_file_name(SOURCE_FILE);
    fs::write(&source_path, serde_json::to_vec(source)?)?;
    let mut command = deslop_command(scan, output)?;
    Ok(command
        .arg(REPLAY_FLAG)
        .arg(source_path)
        .arg(NO_COLOR_FLAG)
        .assert())
}

fn replay(scan: &Path, output: &Path, source: &Value, expected_code: i32) -> Result<Value> {
    let _assertion = replay_assert(scan, output, source)?.code(expected_code);
    read_json_report(&with_ext(output, "json"))
}

/// Replays `source` and asserts the refusal: the usage exit code, the
/// missing `field` by name and the re-scan remedy ([OUTPUT-REPLAY-REQUIRED-FIELDS]).
fn assert_replay_refused(scan: &Path, output: &Path, source: &Value, field: &str) -> Result<()> {
    let _assertion = replay_assert(scan, output, source)?
        .code(USAGE_CODE)
        .stderr(contains(format!("missing field `{field}`")))
        .stderr(contains(RESCAN_REMEDY));
    Ok(())
}

// [OUTPUT-REPLAY-REQUIRED-FIELDS] A report without its include set is refused, never assumed.
#[test]
fn replay_preserves_all_clone_kinds_when_the_original_include_field_is_absent() -> Result<()> {
    let (tmp, scan, original) = measured_with_all_kinds()?;
    assert_eq!(
        metric_field(&original, "total_includes"),
        &serde_json::json!(ALL_KINDS)
    );
    let mut stripped = original.clone();
    remove_metrics(&mut stripped, &["total_includes", "per_kind"])?;
    let output = tmp.path().join(REPLAY_STEM);
    assert_replay_refused(&scan, &output, &stripped, "total_includes")?;
    for extension in ["json", "html", "txt"] {
        assert!(
            !with_ext(&output, extension).exists(),
            "a refused replay writes no {extension} report"
        );
    }
    Ok(())
}

// [EXIT-CODES-KINDS] Replay resolves current configuration like the total gate.
#[test]
fn replay_resolves_current_kind_limits_without_changing_measured_clusters() -> Result<()> {
    let (tmp, scan, original) = measured_with_all_kinds()?;
    let output = tmp.path().join(REPLAY_STEM);
    for (config, exit, breached) in [
        (CONFIG_GATE, BREACH_CODE, true),
        (PASSING_GATE, PASS_CODE, false),
    ] {
        fs::write(scan.join(CONFIG_FILE), config)?;
        let actual = replay(&scan, &output, &original, exit)?;
        assert_eq!(field(&actual, "clusters"), field(&original, "clusters"));
        let kind = per_kind_row(&actual, "identical")
            .ok_or_else(|| anyhow::anyhow!("identical metric missing"))?;
        assert_eq!(field(&kind, "duplicated_loc").as_u64(), Some(KIND_LOC));
        assert_eq!(
            field(field(&kind, "threshold"), "source").as_str(),
            Some("config")
        );
        assert_eq!(
            field(field(&kind, "threshold"), "breached").as_bool(),
            Some(breached)
        );
    }
    Ok(())
}

// [EXIT-CODES-KINDS] A report without per-kind measurements cannot bypass a configured kind gate.
#[test]
fn replay_requires_kind_measurements_when_kind_limits_are_configured() -> Result<()> {
    let (tmp, scan, mut stripped) = measured_with_all_kinds()?;
    remove_metrics(&mut stripped, &["per_kind"])?;
    fs::write(scan.join(CONFIG_FILE), CONFIG_GATE)?;
    assert_replay_refused(&scan, &tmp.path().join(REPLAY_STEM), &stripped, "per_kind")
}

// [EXIT-CODES-KINDS] Opting out bypasses the config for report replay, like the original total gate.
#[test]
fn replay_without_gates_does_not_require_a_configuration_file() -> Result<()> {
    let (tmp, scan, original) = measured_with_all_kinds()?;
    let source = tmp.path().join(SOURCE_FILE);
    fs::write(&source, serde_json::to_vec(&original)?)?;
    let output = tmp.path().join(REPLAY_STEM);
    let mut command = deslop_command(&scan, &output)?;
    let _assertion = command
        .arg(REPLAY_FLAG)
        .arg(source)
        .arg(NO_GATES_FLAG)
        .arg(SPLIT_BY_LANGUAGE_FLAG)
        .arg(CONFIG_FLAG)
        .arg(tmp.path().join(MISSING_CONFIG))
        .arg(NO_COLOR_FLAG)
        .assert()
        .success();
    let actual = read_json_report(&with_ext(&output, "json"))?;
    assert_eq!(field(&actual, "clusters"), field(&original, "clusters"));
    let rows = metric_field(&actual, "per_kind")
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("per-kind measurements missing"))?;
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_eq!(
            field(field(row, "threshold"), "source").as_str(),
            Some("none")
        );
        assert_eq!(
            field(field(row, "threshold"), "breached").as_bool(),
            Some(false)
        );
    }
    assert_eq!(threshold_field(&actual, "source").as_str(), Some("none"));
    Ok(())
}

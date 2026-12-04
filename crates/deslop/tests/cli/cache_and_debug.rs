use std::fmt::Write as _;

use super::support::*;
use crate::common::{
    incremental::{assert_cache_stats, clear_completed_report},
    store::{blob_bytes, blob_paths},
};

/// Runs a default (cache-on, [PIPELINE-INCREMENTAL]) pass over
/// `scan_root`, writing `<prefix>.json` (and siblings), asserts the
/// process succeeded, and returns the JSON report body as a string.
/// Centralises the run-and-read shape shared by the cache tests.
fn run_incremental_pass(scan_root: &Path, output_prefix: &Path) -> Result<String> {
    // [OUTPUT-REPORT-REUSE] These cases isolate the fingerprint cache below the
    // completed-report cache; retain every hit/miss assertion on a real scan.
    clear_completed_report(scan_root)?;
    let mut cmd = deslop_command(scan_root, output_prefix)?;
    let _assertion = cmd.args(["--min-nodes", "8"]).assert().success();
    Ok(fs::read_to_string(with_ext(output_prefix, "json"))?)
}

/// The seeded C# pair, scanned once with the store on into `<tmp>/first`:
/// the cold pass every incremental scenario here starts from.
fn cold_incremental_pass() -> Result<(TempDir, PathBuf, String)> {
    let (tmp, scan_root) = seeded_fixture_root(CSHARP_SMALL_FIXTURE)?;
    let first = run_incremental_pass(&scan_root, &tmp.path().join("first"))?;
    Ok((tmp, scan_root, first))
}

/// Asserts the JSON text reports exactly `hits` / `misses` fingerprint-cache
/// counters, with `why` naming what a different count would mean.
fn assert_hits_misses(json: &str, hits: u8, misses: u8, why: &str) {
    assert!(
        json.contains(&format!("\"hits\": {hits}"))
            && json.contains(&format!("\"misses\": {misses}")),
        "{why}: {json}"
    );
}

#[test]
fn output_path_with_missing_parent_is_created() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path().join("a").join("b").join("c").join("report");
    let mut cmd = fixture_command("csharp-small", &base)?;
    let _assertion = cmd.args(["--min-nodes", "8"]).assert().success();
    assert!(
        base.with_extension("json").exists(),
        "nested-parent json missing"
    );
    assert!(
        base.with_extension("txt").exists(),
        "nested-parent txt missing"
    );
    Ok(())
}

// Implements [EXCLUSION-CONFIG] `report_hide` drops a cluster whose
// members are all hidden and increments `clusters_hidden`.
#[test]
fn report_hide_drops_cluster_when_all_members_hidden() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let config = tmp.path().join("deslop.toml");
    fs::write(&config, "[defaults]\nreport_hide = [\"**/*.cs\"]\n")?;
    let mut cmd = fixture_command("csharp-small", &tmp.path().join(REPORT_OUTPUT_STEM))?;
    let _assertion = cmd
        .args(["--min-nodes", "8", "--config"])
        .arg(&config)
        .assert()
        .success();
    let json = fs::read_to_string(with_ext(&tmp.path().join(REPORT_OUTPUT_STEM), "json"))?;
    assert!(json.contains("\"files_analysed\": 2"));
    assert_not_contains(&json, "\"hidden\": false", "every member should be hidden");
    assert_not_contains(
        &json,
        "\"structural\": 1.0",
        "hidden-only cluster must be dropped from visible list",
    );
    assert_contains(
        &json,
        "\"clusters_hidden\": 1",
        "clusters_hidden must count the suppressed cluster",
    );
    Ok(())
}

// ===========================================================================
// P6 — incremental, perf, fixture-per-bug
// ===========================================================================

// Implements [PIPELINE-INCREMENTAL]: `--incremental` populates the
// fingerprint cache on the first pass and reports every file as a
// miss. A second run over the same unchanged tree must report every
// file as a hit and still surface the duplicated cluster.
#[test]
fn incremental_cache_hits_on_second_run() -> Result<()> {
    let (tmp, scan_root, first_json) = cold_incremental_pass()?;
    assert_contains(&first_json, "\"hits\": 0", "first run must be a clean miss");
    assert_contains(
        &first_json,
        "\"misses\": 2",
        "first run must register two misses",
    );
    let cache_dir = scan_root.join(".deslop/cache").join("fingerprints");
    assert!(
        cache_dir.is_dir(),
        "fingerprint cache directory missing: {}",
        cache_dir.display()
    );
    let second_json = run_incremental_pass(&scan_root, &tmp.path().join("second"))?;
    assert_contains(
        &second_json,
        "\"hits\": 2",
        "second run must hit the cache for both files",
    );
    assert_contains(
        &second_json,
        "\"misses\": 0",
        "second run must have zero misses",
    );
    // Deduplication must still fire even when the fingerprints came
    // from the cache — the rehydration is only useful if downstream
    // clustering sees identical results. The mass-only wire proves the
    // Type-2 cluster by its presence with the mass fields and both
    // occurrences ([RANK-MASS-SUM]); the retired `structural: 1.0`
    // cluster signal no longer exists.
    assert_contains(
        &second_json,
        "\"mass\":",
        "cached run must still detect the Type-2 cluster",
    );
    assert!(
        second_json.contains("\"Alpha.cs\"") && second_json.contains("\"Beta.cs\""),
        "cached run must report both copies of the Type-2 cluster: {second_json}"
    );
    let second_txt = fs::read_to_string(tmp.path().join("second.txt"))?;
    assert_contains(
        &second_txt,
        "cache: 2 hit / 0 miss",
        "text renderer must surface cache stats",
    );
    Ok(())
}

// Implements [PIPELINE-INCREMENTAL] default-on: incremental analysis is
// the first-class path, so a bare run populates the cache. Stats show
// the cache was consulted (every file a miss on a cold tree) and blobs
// land under `.deslop/cache/fingerprints/`.
#[test]
fn default_run_uses_the_cache() -> Result<()> {
    let (tmp, scan_root, _out) = seeded_csharp_small()?;
    run_scan(
        &scan_root,
        &tmp.path().join(REPORT_OUTPUT_STEM),
        &[MIN_NODES_FLAG, MIN_NODES_VALUE],
    )?;
    let json = report_json_text(&tmp)?;
    assert_contains(
        &json,
        "\"misses\": 2",
        "a bare run must consult the cache and miss on a cold tree",
    );
    assert!(
        scan_root
            .join(".deslop/cache")
            .join("fingerprints")
            .is_dir(),
        "a bare run must populate the fingerprint cache",
    );
    Ok(())
}

/// Output stem of the default pass that fills the store.
const WARMING_STEM: &str = "warming";
/// Output stem of the opted-out pass run over that filled store.
const OPTED_OUT_STEM: &str = "opted-out";
/// Source files in `csharp-small`: a cold default pass misses once per file.
const SMALL_FIXTURE_FILES: u64 = 2;
/// The counter value of a pass that never consulted the store.
const NO_CACHE_ACTIVITY: u64 = 0;

/// [CLI-ARG-NO-INCREMENTAL] "Nothing is read, nothing is written" can only be
/// refuted by a store that holds something: over a cold tree there is nothing
/// to read. Fills the store with a default pass, opts out over it, and proves
/// the opted-out pass consulted no blob and changed none.
fn assert_opt_out_ignores_a_warm_store(tmp: &Path, scan_root: &Path) -> Result<()> {
    let warming = tmp.join(WARMING_STEM);
    run_scan(scan_root, &warming, &[MIN_NODES_FLAG, MIN_NODES_VALUE])?;
    assert_cache_stats(
        &read_json_report(&with_ext(&warming, "json"))?,
        NO_CACHE_ACTIVITY,
        SMALL_FIXTURE_FILES,
        "default pass over a cold store",
    );
    let (stored_paths, stored_bytes) = (blob_paths(scan_root)?, blob_bytes(scan_root)?);
    let opted_out = tmp.join(OPTED_OUT_STEM);
    run_scan(
        scan_root,
        &opted_out,
        &[MIN_NODES_FLAG, MIN_NODES_VALUE, NO_INCREMENTAL_FLAG],
    )?;
    assert_cache_stats(
        &read_json_report(&with_ext(&opted_out, "json"))?,
        NO_CACHE_ACTIVITY,
        NO_CACHE_ACTIVITY,
        "--no-incremental over a warm store must read no blob",
    );
    assert_eq!(
        blob_paths(scan_root)?,
        stored_paths,
        "--no-incremental must add and remove no blob"
    );
    assert_eq!(
        blob_bytes(scan_root)?,
        stored_bytes,
        "--no-incremental must rewrite no blob"
    );
    Ok(())
}

// Implements [CLI-ARG-NO-INCREMENTAL], the [PIPELINE-INCREMENTAL] opt-out:
// `--no-incremental` leaves the cache neither read nor written. Stats read
// as a clean no-cache run (both counters zero) and no blobs land on disk, so
// a caller who must not mutate the tree has an explicit way to say so.
#[test]
fn no_incremental_flag_skips_the_cache() -> Result<()> {
    let (tmp, scan_root, _out) = seeded_csharp_small()?;
    run_scan(
        &scan_root,
        &tmp.path().join(REPORT_OUTPUT_STEM),
        &[MIN_NODES_FLAG, MIN_NODES_VALUE, NO_INCREMENTAL_FLAG],
    )?;
    let json = report_json_text(&tmp)?;
    assert_contains(
        &json,
        "\"hits\": 0",
        "--no-incremental must record zero hits",
    );
    assert_contains(
        &json,
        "\"misses\": 0",
        "--no-incremental must not increment misses either",
    );
    assert!(
        !scan_root
            .join(".deslop/cache")
            .join("fingerprints")
            .exists(),
        "--no-incremental must not populate the fingerprint cache",
    );
    assert_opt_out_ignores_a_warm_store(tmp.path(), &scan_root)
}

// Implements [PIPELINE-INCREMENTAL] stale-blob recovery: a corrupt
// cache entry must be treated as a miss and overwritten, not surfaced
// as a hard error. The pipeline still produces a correct report.
#[test]
fn corrupt_cache_entry_degrades_to_miss() -> Result<()> {
    let (tmp, scan_root, _first_json) = cold_incremental_pass()?;
    for blob in blob_paths(&scan_root)? {
        fs::write(&blob, b"not a valid cache blob")?;
    }
    let second_json = run_incremental_pass(&scan_root, &tmp.path().join("second"))?;
    assert_contains(
        &second_json,
        "\"misses\": 2",
        "corrupt entries must be treated as misses",
    );
    assert!(
        second_json.contains("\"mass\":") && second_json.contains("\"Alpha.cs\""),
        "analysis still produces the Type-2 cluster after recovery: {second_json}"
    );
    Ok(())
}

// Implements [PIPELINE-INCREMENTAL] help-text exposure: the
// `--no-incremental` opt-out must be documented so users can discover
// how to turn the cache off without reading the source.
#[test]
fn help_text_documents_incremental_flag() -> Result<()> {
    assert_help_documents(NO_INCREMENTAL_FLAG)
}

// Implements [PIPELINE-INCREMENTAL] content-addressed invalidation —
// the property that makes a cache-on-by-default CLI safe. The cache key
// *is* the file's content hash, so a file edited while nothing was
// watching is unaddressable in the old entry and must be re-parsed,
// while its untouched neighbour still hits. Corpus membership always
// comes from a fresh discovery walk, so the run can never serve a
// snapshot of a tree that no longer exists on disk.
#[test]
fn offline_edit_invalidates_only_the_changed_file() -> Result<()> {
    let (tmp, scan_root, _cold) = cold_incremental_pass()?;
    let warm = run_incremental_pass(&scan_root, &tmp.path().join("warm"))?;
    assert_hits_misses(&warm, 2, 0, "an unchanged tree must hit for every file");
    // Edit one file with no watcher running, exactly as an agent or a
    // `git checkout` would while the LSP is stopped.
    let edited = scan_root.join("Alpha.cs");
    let source = fs::read_to_string(&edited)?;
    fs::write(
        &edited,
        format!("{source}\n// edited with nothing watching\n"),
    )?;
    let after = run_incremental_pass(&scan_root, &tmp.path().join("after"))?;
    assert_contains(
        &after,
        "\"misses\": 1",
        "the edited file must miss and be re-parsed from disk",
    );
    assert_contains(&after, "\"hits\": 1", "the untouched file must still hit");
    // A run against a wiped cache must agree with the warm run — the
    // cache is an accelerator, never a source of truth.
    fs::remove_dir_all(scan_root.join(".deslop").join("cache"))?;
    let rebuilt = run_incremental_pass(&scan_root, &tmp.path().join("rebuilt"))?;
    assert_hits_misses(&rebuilt, 0, 2, "a wiped cache must re-parse everything");
    assert_eq!(
        cluster_count(&rebuilt)?,
        cluster_count(&after)?,
        "cold and warm runs must produce the same clusters",
    );
    Ok(())
}

/// Number of clusters in a rendered JSON report body.
fn cluster_count(json: &str) -> Result<usize> {
    Ok(serde_json::from_str::<Value>(json)?
        .get("clusters")
        .and_then(Value::as_array)
        .map_or(0, Vec::len))
}

// Implements [PIPELINE-INCREMENTAL] cache-write degradation: when
// the cache directory is read-only, the pipeline must log a warning
// and still produce a complete report. Exercises the
// `tracing::warn!(error, "fingerprint cache write failed")` branch
// that is otherwise only reachable on a genuine disk failure.
#[cfg(unix)]
#[test]
fn cache_write_failure_is_degraded_not_fatal() -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let (tmp, scan_root) = temp_scan_dir("src")?;
    seed_scan_root(&fixture("csharp-small"), &scan_root)?;
    let locked_dir = scan_root
        .join(".deslop/cache")
        .join("fingerprints")
        .join("csharp")
        .join(env!("CARGO_PKG_VERSION"))
        .join("8");
    fs::create_dir_all(&locked_dir)?;
    let mut perms = fs::metadata(&locked_dir)?.permissions();
    perms.set_mode(0o555);
    fs::set_permissions(&locked_dir, perms)?;
    run_scan(
        &scan_root,
        &tmp.path().join(REPORT_OUTPUT_STEM),
        &[MIN_NODES_FLAG, MIN_NODES_VALUE],
    )?;
    let mut restore = fs::metadata(&locked_dir)?.permissions();
    restore.set_mode(0o755);
    fs::set_permissions(&locked_dir, restore)?;
    let json = report_json_text(&tmp)?;
    assert_contains(
        &json,
        "\"files_analysed\": 2",
        "pipeline must still report both files",
    );
    Ok(())
}

/// The node floor the synthetic corpus's method template clears.
const SYNTHETIC_MIN_NODES: &str = "30";

// Perf regression guard [PERF-BUDGET-TYPE12]. The user-facing
// budget is <30 s on 100K-LOC C# with no embeddings. We can't assert
// on wallclock directly from `cargo test` (coverage instrumentation
// triples debug runtime), so this test exercises the pipeline on a
// modest synthetic C# corpus and asserts every file parsed + at
// least one cluster was ranked. The wallclock bound is deliberately
// lax — a pure regression guard against infinite loops or
// catastrophic quadratic explosions. The true SLA lives in
// [PERF-BUDGET-TYPE12] and is validated manually against a release
// binary on a real corpus.
#[test]
fn synthetic_corpus_scale_smoke_test() -> Result<()> {
    use std::time::Instant;

    let (tmp, corpus) = temp_scan_dir("corpus")?;
    let files: u32 = 10;
    let methods_per_file: u32 = 10;
    for file_index in 0..files {
        let mut source = String::with_capacity(2048);
        source.push_str("namespace Generated;\npublic class Class");
        source.push_str(&file_index.to_string());
        source.push_str(" {\n");
        for method_index in 0..methods_per_file {
            writeln!(
                &mut source,
                "    public int Method{method_index}(int a, int b) {{ int x = a + b; int y = x * 2; if (y > 0) {{ return y; }} return x - a; }}",
            )
            .unwrap_or_default();
        }
        source.push_str("}\n");
        fs::write(corpus.join(format!("Class{file_index}.cs")), source)?;
    }
    let started = Instant::now();
    run_scan(
        &corpus,
        &tmp.path().join(REPORT_OUTPUT_STEM),
        &[MIN_NODES_FLAG, SYNTHETIC_MIN_NODES],
    )?;
    let elapsed = started.elapsed();
    // 180 s is a regression guard, not a performance SLA. The real
    // budget is validated manually. A release-mode run against this
    // corpus takes well under a second.
    assert!(
        elapsed.as_secs() < 180,
        "synthetic corpus ran for {elapsed:?} — something is catastrophically wrong",
    );
    let json = report_json_text(&tmp)?;
    assert_contains(
        &json,
        "\"files_analysed\": 10",
        "synthetic corpus must analyse every generated file",
    );
    // Every file shares the identical method template, so the
    // ranked output must contain at least one cluster — catches
    // pipelines that silently drop everything. The mass-only wire
    // carries the mass fields instead of the retired `weight`.
    assert!(
        json.contains("\"mass\":") && json.contains("\"rank\":"),
        "synthetic corpus produced no clusters: {json}"
    );
    Ok(())
}

// Implements the fixture-per-bug workflow from
// `.claude/skills/fix-bug/SKILL.md`: every bug reproduced into
// `tests/fixtures/bug-*/` becomes a permanent e2e test. This is the
// seed example — an empty C# class body used to be silently dropped
// before the sibling-window fingerprint pass existed; the assertion
// below pins that behaviour so the bug cannot regress.
#[test]
fn bug_fixture_walks_trivial_class_body_without_panicking() -> Result<()> {
    let (tmp, mut cmd) = fixture_run_command("bug-empty-class")?;
    let _assertion = cmd.args(["--min-nodes", "4"]).assert().success();
    let json = report_json_text(&tmp)?;
    assert_contains(
        &json,
        "\"files_analysed\": 1",
        "empty-class fixture must still analyse its one file",
    );
    Ok(())
}

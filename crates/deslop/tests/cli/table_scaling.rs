//! [DECISION-PAIRWISE-BOUND] [DECISION-INDEX-EXACT] [DECISION-WORKER-POOL]
//! A workspace of generated tables scans with work that grows with its rows,
//! not with the pairs of rows, and still reports the one real copy in it.
//!
//! `deslop-lsp` 0.52.1 held a core for over 28 minutes on a Flutter checkout:
//! copy recovery had a billion row pairs in reach and probed them all, on a
//! fresh thread set per batch. This drives the real CLI over the same table
//! shapes at two sizes and reads the scan's own counters back from its log,
//! so the proof is a count, never a stopwatch.

use deslop_test_support::generated_tables::{
    write_workspace, TableRows, COPY_FILES, COPY_LINES, EDITED_COPY_FILE,
};

use super::support::*;
use crate::common::{cluster_kind, clusters, deslop_cmd, occurrence_line_span, occurrences};

const LOG_TO_CONSOLE_FLAG: &str = "--log-to-console";
const LOG_LEVEL_FLAG: &str = "--log-level";
const INFO_LEVEL: &str = "info";
const EMBEDDINGS_FLAG: &str = "--embeddings";
const EMBEDDINGS_OFF: &str = "off";
const JOBS_FLAG: &str = "--jobs";
const SCAN_DIR: &str = "tables";
/// The smaller workspace, and how many times larger the second one is.
const BASE_ROWS: TableRows = TableRows {
    icons: 1_000,
    coordinates: 2_000,
    strings: 1_000,
};
const GROWTH: usize = 4;
/// The worker budget the scan is held to.
const WORKER_BUDGET: usize = 2;
/// Recovery must probe fewer than a tenth of the pairs in its reach.
const REACH_PER_PROBE: u64 = 10;
/// Pairs in reach grow with the square of the rows: at least this many
/// times more when the rows grow [`GROWTH`]-fold.
const MIN_REACH_GROWTH: u64 = 8;
/// The log lines the counters are read from, and their fields.
const WORKLOAD_LINE: &str = "copy recovery workload";
const RECOVERED_LINE: &str = "copy edges recovered";
const RENDER_LINE: &str = "render complete";
const PAIRS_IN_REACH: &str = "pairs_in_reach=";
const MAX_MEMBERS: &str = "max_members=";
const PROBED: &str = "probed=";
const THREADS_SPAWNED: &str = "threads_spawned=";
/// The copy the workspace plants: every ledger file from its header constant
/// down is nearly identical, and the two unedited functions are identical.
const NEAR_COPY_LINES: (u64, u64) = (2, COPY_LINES.1);
const NEAR_COPY_KIND: &str = "nearly_identical";
const EXACT_COPY_KIND: &str = "identical";
const EXPECTED_CLUSTERS: usize = 2;
/// Lines counted as duplicated: three near copies of 13 code lines.
const DUPLICATED_LOC: u64 = 39;

/// `rows` scaled `factor`-fold in every table.
fn scaled(rows: TableRows, factor: usize) -> TableRows {
    TableRows {
        icons: rows.icons.saturating_mul(factor),
        coordinates: rows.coordinates.saturating_mul(factor),
        strings: rows.strings.saturating_mul(factor),
    }
}

/// The counters one scan logged.
#[derive(Debug)]
struct Counters {
    pairs_in_reach: u64,
    max_members: u64,
    probed: u64,
    threads_spawned: u64,
}

/// The number after `field` on the one log line holding `line`.
fn logged(stderr: &str, line: &str, field: &str) -> Result<u64> {
    let found = stderr
        .lines()
        .find(|candidate| candidate.contains(line))
        .ok_or_else(|| anyhow::anyhow!("the log holds no `{line}` line:\n{stderr}"))?;
    let (_, rest) = found
        .split_once(field)
        .ok_or_else(|| anyhow::anyhow!("`{line}` logs no `{field}` field: {found}"))?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Ok(digits.parse()?)
}

/// Scans a generated workspace of `rows`, returning its report and counters.
fn scan(rows: TableRows) -> Result<(Value, Counters)> {
    let (tmp, root) = temp_scan_dir(SCAN_DIR)?;
    write_workspace(&root, rows)?;
    let budget = WORKER_BUDGET.to_string();
    let mut command = deslop_cmd(&root, &tmp.path().join(REPORT_OUTPUT_STEM))?;
    let assertion = command
        .env_remove("RUST_LOG")
        .args([
            EMBEDDINGS_FLAG,
            EMBEDDINGS_OFF,
            JOBS_FLAG,
            &budget,
            LOG_LEVEL_FLAG,
            INFO_LEVEL,
            LOG_TO_CONSOLE_FLAG,
            NO_COLOR_FLAG,
        ])
        .assert()
        .success();
    let stderr = String::from_utf8(assertion.get_output().stderr.clone())?;
    let report = read_json_report(&with_ext(&tmp.path().join(REPORT_OUTPUT_STEM), "json"))?;
    let counters = Counters {
        pairs_in_reach: logged(&stderr, WORKLOAD_LINE, PAIRS_IN_REACH)?,
        max_members: logged(&stderr, WORKLOAD_LINE, MAX_MEMBERS)?,
        probed: logged(&stderr, RECOVERED_LINE, PROBED)?,
        threads_spawned: logged(&stderr, RENDER_LINE, THREADS_SPAWNED)?,
    };
    Ok((report, counters))
}

/// Each occurrence of `cluster` as `(path, first line, last line)`, sorted.
fn occurrence_spans(cluster: &Value) -> Vec<(String, u64, u64)> {
    let mut spans: Vec<(String, u64, u64)> = occurrences(cluster)
        .iter()
        .map(|occurrence| {
            let (first, last) = occurrence_line_span(occurrence);
            let path = occurrence.get("path").and_then(Value::as_str);
            (path.unwrap_or_default().to_owned(), first, last)
        })
        .collect();
    spans.sort();
    spans
}

/// `files` at `lines`, as [`occurrence_spans`] reports them.
fn expected_spans(files: &[&str], lines: (u64, u64)) -> Vec<(String, u64, u64)> {
    let mut spans: Vec<(String, u64, u64)> = files
        .iter()
        .map(|file| ((*file).to_owned(), lines.0, lines.1))
        .collect();
    spans.sort();
    spans
}

/// The report holds the planted copy and nothing else: no table row is a
/// duplicate of another, however many rows there are.
fn assert_only_the_planted_copy(report: &Value, rows: TableRows) {
    let found = clusters(report);
    assert_eq!(found.len(), EXPECTED_CLUSTERS, "at {rows:?}: {found:#?}");
    let [near, exact] = found else {
        return;
    };
    assert_eq!(
        near.get("rank").and_then(Value::as_u64),
        Some(1),
        "{rows:?}"
    );
    assert_eq!(cluster_kind(near), NEAR_COPY_KIND, "{rows:?}");
    let every_ledger = [COPY_FILES[0], COPY_FILES[1], EDITED_COPY_FILE];
    assert_eq!(
        occurrence_spans(near),
        expected_spans(&every_ledger, NEAR_COPY_LINES),
        "{rows:?}"
    );
    assert_eq!(
        exact.get("rank").and_then(Value::as_u64),
        Some(2),
        "{rows:?}"
    );
    assert_eq!(cluster_kind(exact), EXACT_COPY_KIND, "{rows:?}");
    assert_eq!(
        occurrence_spans(exact),
        expected_spans(&COPY_FILES, COPY_LINES),
        "{rows:?}"
    );
    assert_eq!(
        metric_field(report, "duplicated_loc").as_u64(),
        Some(DUPLICATED_LOC),
        "{rows:?}"
    );
}

/// Recovery reached its pairs through the index, on the budgeted workers.
fn assert_bounded_work(counters: &Counters, rows: TableRows) -> Result<()> {
    let total = u64::try_from(rows.total())?;
    assert!(
        counters.max_members >= u64::try_from(rows.icons)?,
        "the icon table must reach recovery as one group: {counters:?} at {rows:?}"
    );
    assert!(
        counters.pairs_in_reach > total.saturating_mul(total) / REACH_PER_PROBE,
        "the workload must hold a quadratic reach to bound: {counters:?} at {rows:?}"
    );
    assert!(
        counters.probed <= total,
        "probes must stay within one per row: {counters:?} at {rows:?}"
    );
    assert!(
        counters.probed.saturating_mul(REACH_PER_PROBE) < counters.pairs_in_reach,
        "recovery probed too much of its reach: {counters:?} at {rows:?}"
    );
    assert!(
        counters.threads_spawned <= u64::try_from(WORKER_BUDGET)?,
        "the scan started more threads than its budget: {counters:?} at {rows:?}"
    );
    Ok(())
}

#[test]
fn generated_tables_scan_with_linear_probes_and_report_only_the_real_copy() -> Result<()> {
    let larger = scaled(BASE_ROWS, GROWTH);
    let (small_report, small) = scan(BASE_ROWS)?;
    let (large_report, large) = scan(larger)?;
    for (report, counters, rows) in [
        (&small_report, &small, BASE_ROWS),
        (&large_report, &large, larger),
    ] {
        assert_only_the_planted_copy(report, rows);
        assert_bounded_work(counters, rows)?;
    }
    assert!(
        large.pairs_in_reach >= small.pairs_in_reach.saturating_mul(MIN_REACH_GROWTH),
        "reach must grow with the square of the rows: {small:?} then {large:?}"
    );
    assert_eq!(
        small_report.get("clusters"),
        large_report.get("clusters"),
        "more table rows must not change the reported copy"
    );
    Ok(())
}

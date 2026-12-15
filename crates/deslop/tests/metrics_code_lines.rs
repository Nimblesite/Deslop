//! [METRICS-CODE-LINES] Comments, blanks and hidden files are in neither
//! half of a duplication percentage.
//!
//! One eight-line function is copied into two files and nothing else is
//! code, so every arrangement below reads 100%.

use std::fs;

use anyhow::Result;

use crate::common::{
    scan_dir::{run_report_min_nodes, temp_scan_dir},
    verdict::{analysed_loc, duplicated_loc, duplication_percent},
    *,
};

const MIN_NODES: &str = "4";
const COPIES: [&str; 2] = ["alpha.py", "beta.py"];
const COPY_LOC: u64 = 8;
const REPO_LOC: u64 = 16;
const ALL: f64 = 100.0;
const COPY: &str = "def settle_ledger(entries, floor, penalty):
    balance = 0
    for entry in entries:
        balance += entry.amount
    if balance < floor:
        balance -= penalty
    record(balance)
    return balance
";
const GENERATED_ONE: &str = "# @generated
class RowOne:
    table = \"one\"
    key = 4
";
const GENERATED_TWO: &str = "# @generated
class RowTwo:
    table = \"two\"
    key = 9
";

/// Scans `files` and asserts the two copies are all the code there is.
fn assert_fully_duplicated(label: &str, files: &[(&str, String)]) -> Result<()> {
    let (_tmp, root) = temp_scan_dir("src")?;
    for (name, source) in files {
        fs::write(root.join(name), source)?;
    }
    let report = run_report_min_nodes(&root, MIN_NODES)?;
    assert_eq!(analysed_loc(&report), REPO_LOC, "{label}: {report:#}");
    assert_eq!(duplicated_loc(&report), REPO_LOC, "{label}: {report:#}");
    assert!(
        approx(duplication_percent(&report), ALL),
        "{label}: {report:#}"
    );
    let rows = per_file_metrics(&report);
    assert_eq!(
        rows.len(),
        COPIES.len(),
        "{label}: only shown files: {report:#}"
    );
    for (row, name) in rows.iter().zip(COPIES) {
        assert_eq!(field(row, "path").as_str(), Some(name), "{label}: {row:#}");
        assert_eq!(
            field(row, "analysed_loc").as_u64(),
            Some(COPY_LOC),
            "{label}"
        );
        assert_eq!(
            field(row, "duplicated_loc").as_u64(),
            Some(COPY_LOC),
            "{label}"
        );
    }
    Ok(())
}

/// Both copies, each written as `source`.
fn both(source: &str) -> Vec<(&'static str, String)> {
    COPIES
        .iter()
        .map(|name| (*name, source.to_owned()))
        .collect()
}

#[test]
fn comments_blanks_and_generated_files_never_move_the_percentage() -> Result<()> {
    let banner = "# one\n# two\n# three\n\n";
    let inner = COPY.replace("    for", "\n    # each entry\n    for");
    assert_fully_duplicated("bare", &both(COPY))?;
    assert_fully_duplicated("comments above", &both(&format!("{banner}{COPY}")))?;
    assert_fully_duplicated("comments inside", &both(&inner))?;
    assert_fully_duplicated("comments below", &both(&format!("{COPY}\n\n{banner}")))?;
    let mut generated = both(COPY);
    generated.push(("row_one.py", GENERATED_ONE.to_owned()));
    generated.push(("row_two.py", GENERATED_TWO.to_owned()));
    assert_fully_duplicated("generated files beside", &generated)
}

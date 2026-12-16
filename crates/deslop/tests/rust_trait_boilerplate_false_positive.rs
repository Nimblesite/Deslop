//! [CLONE-NOISE-RUST-TRAIT-ADAPTERS] Implementing one trait is not copying.
//!
//! Three exporters implement the same trait. `csv.rs` and `ledger.rs` hold
//! the same body with two literals changed, so they are copies. `archive.rs`
//! shares only what the trait mandates, so it joins no finding.

use std::collections::BTreeSet;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::common::{scan_dir::run_report_min_nodes, *};

const FIXTURE: &str = "rust-trait-implementations";
const DEFAULT_MIN_NODES: &str = "30";
const COPIES: [&str; 2] = ["csv.rs", "ledger.rs"];
const TOP_RANK: u64 = 1;
const FIRST_LINE: u64 = 1;
const LAST_LINE: u64 = 20;

/// Asserts `copy` is the two copied files, each whole, and nothing else.
fn assert_whole_file_copies(copy: &Value) {
    assert_eq!(
        occurrence_path_set(copy),
        BTreeSet::from(COPIES),
        "{copy:#}"
    );
    let copies = occurrences(copy);
    assert_eq!(copies.len(), COPIES.len(), "one copy per file: {copy:#}");
    for occurrence in copies {
        assert_eq!(occurrence["start_line"], FIRST_LINE, "{copy:#}");
        assert_eq!(occurrence["end_line"], LAST_LINE, "{copy:#}");
    }
}

#[test]
fn only_the_copied_implementation_of_a_shared_trait_is_reported() -> Result<()> {
    let report = run_report_min_nodes(&fixture(FIXTURE), DEFAULT_MIN_NODES)?;
    let found = clusters(&report);
    assert_eq!(found.len(), 1, "one copied pair, nothing else: {report:#}");
    let copy = found.first().context("the copied pair")?;
    assert_eq!(copy["rank"], TOP_RANK, "{copy:#}");
    assert_eq!(cluster_kind(copy), NEARLY_IDENTICAL_KIND, "{copy:#}");
    assert_whole_file_copies(copy);
    let hidden = report.get("clusters_hidden").and_then(Value::as_u64);
    assert_eq!(hidden, Some(0), "no filter hides a finding: {report:#}");
    Ok(())
}

/// Every signature line is small enough to be a candidate.
const SMALL_MIN_NODES: &str = "10";
const TRAIT_FILE: &str = "exporter.rs";
const SIGNATURE_LINE: u64 = 10;

#[test]
fn a_required_signature_is_no_copy_of_its_implementations() -> Result<()> {
    let report = run_report_min_nodes(&fixture(FIXTURE), SMALL_MIN_NODES)?;
    let found = clusters(&report);
    let copy = found.first().context("the copied pair")?;
    assert_eq!(cluster_kind(copy), NEARLY_IDENTICAL_KIND, "{copy:#}");
    assert_whole_file_copies(copy);
    for cluster in found {
        assert!(
            !occurrence_path_set(cluster).contains(TRAIT_FILE),
            "{cluster:#}"
        );
        let only_signatures = occurrences(cluster)
            .iter()
            .all(|at| at["start_line"] == SIGNATURE_LINE && at["end_line"] == SIGNATURE_LINE);
        assert!(!only_signatures, "{cluster:#}");
    }
    Ok(())
}

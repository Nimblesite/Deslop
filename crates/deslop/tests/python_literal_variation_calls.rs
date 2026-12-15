//! E2E pins for [CLONE-NOISE-LITERAL-VARIATION-CALLS] on the Python
//! fixtures from GH #70, #71 and #79: a family of test functions whose
//! only variation is the string-literal arguments of an extracted helper
//! is scaffolding, not duplicate logic. The GH #70 pin locks the family (three-plus member) arm of
//! the filter so the pair-visibility bound cannot regress it.
//!
//! gh #79 is the same family stated from the other end — "these ARE the
//! deduplicated form": every occurrence is a one-line invocation of an
//! already-extracted helper, varying only in its literal arguments, so
//! there is nothing left to extract. #71 is the opposite case: each member
//! builds an f-string route, calls a raw client and asserts on the
//! response, so the whole unit is pasted and must be reported (gh #467).
//!
//! Every family member here ends in a call-free `assert` on the value
//! its varying call bound, so both pins are also the E2E pins for
//! [CLONE-NOISE-LITERAL-VARIATION-CALLS-COVERED-STATEMENT]: without the
//! lone-assertion admission the covered-statement precondition rejects
//! every member and `hidden` falls to zero. The companion negative pin
//! is `rename_needs_an_anchor`, which keeps two-or-more call-free
//! statements blocking the filter.
//!
//! Both fixtures stage a false-negative control — a byte-identical
//! `settle_ledger` pair unrelated to the family — and both assertions go
//! through `negative_pin`. Before that control existed these suites
//! asserted `cluster_count == 0` and nothing else, which a detector that
//! had stopped producing candidates would have satisfied perfectly.
//!
//! The control is not a spot check either. Its bucket, every one of its
//! signals, its rank, its occurrence count and the four metric figures
//! it accounts for are all fixed by the fixture bytes, so all of them
//! are asserted as determined values ([RANK-MASS-SUM], [METRICS-REPO]).

use anyhow::Result;

use crate::common::{
    negative_pin::{assert_suppressed_family, SuppressedFamily},
    *,
};

/// The false-negative control staged in every fixture here.
const CONTROL: [&str; 2] = ["control_clone_a.py", "control_clone_b.py"];

/// Duplicated lines the control clone accounts for: eight lines, twice.
const CONTROL_LOC: u64 = 16;

/// Both fixtures hold the family in one file beside the control pair.
const FILES_ANALYSED: u64 = 3;

/// The gh #70/#79 fixture and the one file its family lives in.
const WRITE_FIXTURE: &str = "python-issue-70-test-data-variation";
const WRITE_FAMILY: [&str; 1] = ["test_write_file_calls.py"];
const WRITE_LABEL: &str = "gh #70/#79 literal-variation call family";
/// Min-nodes 8 (like the Dart #70 pin): the family members are whole
/// call statements, while 4-node one-line dict fragments below that
/// threshold are a separate data-shape question this fixture does not
/// pin.
const WRITE_MIN_NODES: u32 = 8;
// The pasted endpoint tests, which are duplication.
const ENDPOINT_FIXTURE: &str = "python-issue-71-rest-endpoint-shape";
const ENDPOINT_FILE: &str = "test_endpoints.py";
const ENDPOINT_MIN_NODES: u32 = 4;
// The pin requires an exact suppressed family and a surviving byte-identical control.
fn assert_family_is_scaffolding(
    fixture_dir: &str,
    min_nodes: u32,
    label: &str,
    family: &[&str],
) -> Result<()> {
    let report = run_report(&fixture(fixture_dir), min_nodes)?;
    assert_suppressed_family(
        &report,
        label,
        &SuppressedFamily {
            family_files: family,
            control_files: &CONTROL,
            control_loc: CONTROL_LOC,
            files_analysed: FILES_ANALYSED,
        },
    )
}

// GH #70 / #79 regression: four `test_*_write` functions call the same
// helper with differing path/content/id literals — varying test data at
// the call site of an already-extracted helper, not extractable
// duplication.
#[test]
fn write_file_call_family_is_suppressed_while_a_real_clone_survives() -> Result<()> {
    assert_family_is_scaffolding(WRITE_FIXTURE, WRITE_MIN_NODES, WRITE_LABEL, &WRITE_FAMILY)
}

/// The whole unit each endpoint test repeats, at its own lines.
const ENDPOINT_SPANS: [(u64, u64); 4] = [(1, 6), (9, 14), (17, 22), (25, 30)];
const ENDPOINT_FOUND: usize = 2;

// GH #467: four `test_delete_*` tests each build a route, call the client
// and assert on the response, and no helper exists for them to call. Two
// copies were always reported; four must be too
// ([CLONE-NOISE-LITERAL-VARIATION-CALLS-COPIED-UNIT]).
#[test]
fn every_copy_of_a_pasted_endpoint_test_is_reported() -> Result<()> {
    let report = run_report(&fixture(ENDPOINT_FIXTURE), ENDPOINT_MIN_NODES)?;
    let found = clusters(&report);
    assert_eq!(
        found.len(),
        ENDPOINT_FOUND,
        "the family and the control: {report:#}"
    );
    let family = expect_cluster_spanning(&report, &[ENDPOINT_FILE])?;
    let spans: Vec<(u64, u64)> = occurrences(family)
        .iter()
        .filter_map(|at| Some((at["start_line"].as_u64()?, at["end_line"].as_u64()?)))
        .collect();
    assert_eq!(spans, ENDPOINT_SPANS, "{family:#}");
    assert_eq!(cluster_kind(family), NEARLY_IDENTICAL_KIND, "{family:#}");
    let _control = expect_cluster_spanning(&report, &CONTROL)?;
    Ok(())
}

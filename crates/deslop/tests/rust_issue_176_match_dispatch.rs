//! E2E regression for GH #176: runs of `match` arms of the shape
//! `PATH::IDENT => Ok(handler(args))` collapse to one structure under
//! Type-2 normalisation, so the sibling-window pass matches one window of
//! arms against another window of arms within the *same* dispatch `match`.
//! These are routing tables — each arm maps a distinct command to a
//! distinct handler — and are not extractable duplication. The cluster
//! must never surface in the report.
//! Spec: [CLONE-NOISE-RUST-MATCH-DISPATCH].

use anyhow::Result;

use crate::common::*;

/// The node floor match-dispatch arms are judged at — low enough that
/// the arms would cluster if they were not filtered.
const MATCH_DISPATCH_MIN_NODES: u32 = 3;

#[test]
fn rust_match_dispatch_arms_do_not_cluster_as_duplicates() -> Result<()> {
    assert_publishes_nothing(
        "rust-issue-176-match-dispatch",
        MATCH_DISPATCH_MIN_NODES,
        "a `match` dispatch table routes distinct commands to distinct handlers",
    )
}

#[test]
fn rust_verbatim_copied_match_arms_still_cluster() -> Result<()> {
    let report = run_report(
        &fixture("rust-issue-176-verbatim-copy"),
        MATCH_DISPATCH_MIN_NODES,
    )?;
    let cross_file = clusters(&report)
        .iter()
        .any(|cluster| occurrence_path_set(cluster).len() >= 2);
    assert!(
        cross_file,
        "a run of `match` arms copy-pasted verbatim across two files is \
         genuine duplication and must still surface as a cluster: {report:#}"
    );
    Ok(())
}

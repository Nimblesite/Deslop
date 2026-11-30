//! E2E regression for GH #104 [CLONE-NOISE-PY-MODULE-PREAMBLE].
//!
//! A sibling-window fingerprint can cover a contiguous run of >=2
//! module-level definitions — a test-module preamble of several small
//! helpers/fixtures. Two unrelated test files that happen to open with
//! the same number of equally-shaped helpers then cluster as duplicates
//! (`structural=1.00`, `token_jaccard=1.00`) even though every helper's
//! body differs. Matching a "block of declarations" is not duplication.
//!
//! The fix suppresses such a cluster ONLY when no two members share
//! identical definition bodies — so a genuinely copy-pasted helper
//! module (same bodies across files) still surfaces. This test pins both
//! directions: the differently-bodied preamble is hidden, and the
//! verbatim-copied helper module stays visible.

use std::path::Path;

use anyhow::Result;
use serde_json::Value;

use crate::common::*;

fn clone_spans_both_files(
    report: &Value,
    scan_root: &Path,
    needle: &str,
    left_path: &str,
    right_path: &str,
) -> Result<bool> {
    clusters(report).iter().try_fold(false, |found, cluster| {
        let paths = occurrence_paths(cluster);
        let texts = occurrence_texts(scan_root, cluster)?;
        let touches = texts.iter().any(|text| text.contains(needle));
        let left = paths.iter().any(|path| path.contains(left_path));
        let right = paths.iter().any(|path| path.contains(right_path));
        Ok::<bool, anyhow::Error>(found || (touches && left && right))
    })
}

// GH #104 acceptance: a module preamble of differently-bodied helpers
// from two unrelated test files must NOT surface as duplicate logic.
#[test]
fn differently_bodied_module_preamble_does_not_surface() -> Result<()> {
    let scan_root = fixture("python-issue-104-module-preamble");
    let report = run_report(&scan_root, 8)?;
    let encode = clusters_touching(&report, &scan_root, "def encode_payload(")?;
    let build = clusters_touching(&report, &scan_root, "def build_url(")?;
    assert!(
        encode.is_empty() && build.is_empty(),
        "two test files that merely open with the same number of equally \
         shaped — but differently bodied — helpers must not cluster as \
         duplication: encode={encode:#?} build={build:#?}"
    );
    Ok(())
}

// GH #104 over-suppression guard: a helper module copied verbatim into
// two files (identical bodies) IS real duplication and must still
// surface — the suppression keys on body divergence, not name divergence.
#[test]
fn verbatim_copied_helper_module_still_surfaces() -> Result<()> {
    let scan_root = fixture("python-issue-104-genuine-copy");
    let report = run_report(&scan_root, 8)?;
    let copied = clusters_touching(&report, &scan_root, "def checksum(")?;
    assert!(
        !copied.is_empty(),
        "a verbatim-copied helper module must still surface as duplication: \
         {:#?}",
        clusters(&report)
    );
    let spans_both_files = clone_spans_both_files(
        &report,
        &scan_root,
        "checksum",
        "billing_helpers.py",
        "billing_helpers_copy.py",
    )?;
    assert!(
        spans_both_files,
        "the surviving clone must span both copies of the helper module: {:#?}",
        clusters(&report)
    );
    Ok(())
}

// GH #104 hardest case: a verbatim-copied preamble (service_a/service_b)
// and a same-shaped-but-differently-bodied lookalike (widget_helpers) all
// share one structural fingerprint, so the clusterer merges them into a
// single cluster. A names-only guard would suppress the whole cluster —
// destroying the genuine service_a/service_b clone. The body-equivalence
// guard must keep it: two members share identical bodies, so the cluster
// carries real duplication and stays visible.
#[test]
fn verbatim_copy_among_lookalikes_still_surfaces() -> Result<()> {
    let scan_root = fixture("python-issue-104-mixed-copy-lookalike");
    let report = run_report(&scan_root, 8)?;
    let surfaces_genuine_copy = clone_spans_both_files(
        &report,
        &scan_root,
        "encode_token",
        "service_a.py",
        "service_b.py",
    )?;
    assert!(
        surfaces_genuine_copy,
        "a verbatim copy hiding among same-shape lookalikes must still \
         surface — the guard keys on body divergence, not names: {:#?}",
        clusters(&report)
    );
    Ok(())
}

/// The copied module: three of its four helpers are byte-identical in
/// both files, the fourth gained a parameter in the copy.
const PARTLY_EDITED_FIXTURE: &str = "python-issue-104-partly-edited-copy";
const LEDGER: &str = "ledger.py";
const LEDGER_COPY: &str = "ledger_copy.py";
/// The helpers copied byte for byte, which every reported copy must hold.
const COPIED_HELPERS: [&str; 3] = [
    "def parse_amount(",
    "def apply_fee(",
    "def summarise(",
];
const COPIES: usize = 2;
const PARTLY_EDITED_MIN_NODES: u32 = 30;

// [CLONE-NOISE-PY-MODULE-PREAMBLE] The guard keys on body divergence:
// a module whose helpers are mostly byte-identical is a copy, not a
// coincidental preamble shape, even when one helper was edited. The
// concatenated-body comparison convicted it and the report went empty
// (fastapi `docs_src/security/tutorial005_*`).
#[test]
fn partly_edited_copied_module_still_surfaces() -> Result<()> {
    let scan_root = fixture(PARTLY_EDITED_FIXTURE);
    let report = run_report(&scan_root, PARTLY_EDITED_MIN_NODES)?;
    let top = clusters(&report)
        .first()
        .ok_or_else(|| anyhow::anyhow!("the copied module must be reported: {report:#}"))?;
    let paths = occurrence_paths(top);
    assert_eq!(paths.len(), COPIES, "one copy per file: {top:#}");
    assert!(
        paths.iter().any(|path| path.ends_with(LEDGER))
            && paths.iter().any(|path| path.ends_with(LEDGER_COPY)),
        "the top cluster spans both modules: {paths:?}"
    );
    assert!(
        cluster_kind(top) != "structural_only",
        "copied helpers are a clone, not a shape: {top:#}"
    );
    for text in occurrence_texts(&scan_root, top)? {
        for helper in COPIED_HELPERS {
            assert!(text.contains(helper), "each copy holds `{helper}`: {text}");
        }
    }
    Ok(())
}

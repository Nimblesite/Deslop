//! The GH #119 role-gate contract, asserted once for every language
//! ([CLONE-NOISE-EMBEDDING-ROLE-MISMATCH]).
//!
//! The gate requires an embedding-dominant pair to be role/context
//! compatible — all classes, or all functions — before it enters
//! closure, because a class definition and a function have no safe shared
//! extraction. Proving that takes two assertions per language and
//! they pull in opposite directions: the offending cross-role pair must
//! be suppressed, and a same-role behaviour-equivalent pair must not be.
//!
//! Both are written here rather than per language. A per-suite copy is
//! duplication this repository's own gate counts against it, and worse,
//! it lets one language's copy drift into asserting less than another's
//! — which is exactly how a role gate comes to be "covered" in four
//! places and enforced in none. What is per language is data: the
//! fixtures and the source markers that name each role
//! ([`ROLE_GATE_CASES`]).
//!
//! Imported explicitly with `use crate::common::role_gate::*;`, for the
//! same reason as `signals`.

use std::path::Path;

use serde_json::Value;

use super::{
    clusters, clusters_hidden, embeddings::scan_fixture_copy_with_mock, field, fixture,
    occurrence_texts, run_report, seed, signals::assert_structural_only_contract, Result,
};

/// Subtree-size floor every #119 fixture is scanned at.
pub(crate) const ROLE_GATE_MIN_NODES: u32 = 5;
const NO_HIDDEN_COMPONENTS: u64 = 0;
/// The embedding pass must index at least one subtree before pair
/// admission, or the gate was never consulted.
const MINIMUM_INDEXED_EMBEDDINGS: u64 = 1;
/// Source text unique to the class body in each role-mismatch fixture, and
/// to the top-level function body it must not pair with — both fixtures
/// were authored to the same shape.
const CLASS_MARKER: &str = "alpha = 0";
const FUNCTION_MARKER: &str = "saved.bind";

/// [`ROLE_GATE_MIN_NODES`] as the flag spelling the mock-embedder helpers take.
fn min_nodes() -> String {
    ROLE_GATE_MIN_NODES.to_string()
}

/// One language's GH #119 fixtures and the markers that read their
/// reports black-box: `class_marker` / `function_marker` name text unique
/// to each role's body, `recursive_marker` / `iterative_marker` the two
/// members of the same-role pair, and `semantic_group` the
/// behaviour-equivalence the mock embedder must be told about (a genuinely
/// Type-4 pair shares no content a statistic can measure).
pub(crate) struct RoleGateCase {
    /// The language, as failure messages name it.
    pub(crate) language: &'static str,
    /// The fixture pairing a class with a top-level function by topic.
    pub(crate) mismatch_fixture: &'static str,
    /// The fixture holding two behaviour-equivalent functions.
    pub(crate) same_role_fixture: &'static str,
    /// Text unique to the class body.
    pub(crate) class_marker: &'static str,
    /// Text unique to the function body.
    pub(crate) function_marker: &'static str,
    /// Text unique to the recursive member of the same-role pair.
    pub(crate) recursive_marker: &'static str,
    /// Text unique to the iterative member of the same-role pair.
    pub(crate) iterative_marker: &'static str,
    /// The function names the mock embedder treats as behaviour-equivalent.
    pub(crate) semantic_group: &'static [&'static str],
}

/// Every language the gate is proven for, so each suite iterates the same
/// cases: a language missing here is a language whose gate is unproven.
pub(crate) const ROLE_GATE_CASES: &[RoleGateCase] = &[
    RoleGateCase {
        language: "Dart",
        mismatch_fixture: "dart-issue-119-role-mismatch",
        same_role_fixture: "dart-issue-119-same-role",
        class_marker: CLASS_MARKER,
        function_marker: FUNCTION_MARKER,
        recursive_marker: "totalRecursive",
        iterative_marker: "while (index",
        semantic_group: &["totalRecursive", "totalIterative"],
    },
    RoleGateCase {
        language: "Python",
        mismatch_fixture: "python-issue-119-role-mismatch",
        same_role_fixture: "python-issue-119-same-role",
        class_marker: CLASS_MARKER,
        function_marker: FUNCTION_MARKER,
        recursive_marker: "total_recursive",
        iterative_marker: "while index",
        semantic_group: &["total_recursive", "total_iterative"],
    },
];

/// [CLONE-NOISE-EMBEDDING-ROLE-MISMATCH] acceptance: an embedding-dominant
/// pair whose members have different top-level roles — a `class`
/// definition and a top-level function — must be rejected before closure.
///
/// A surviving cluster covering both markers is the role-mismatch
/// signature; matching on the rendered occurrence text is what makes this
/// a black-box assertion about the report rather than about internals.
pub(crate) fn assert_role_mismatch_is_suppressed(
    case: &RoleGateCase,
    endpoint: &str,
) -> Result<()> {
    let scan_root = fixture(case.mismatch_fixture);
    let report = scan_fixture_copy_with_mock(&scan_root, &min_nodes(), endpoint)?;
    let offenders = cross_role_pairs(&report, &scan_root, case)?;
    assert!(
        offenders.is_empty(),
        "a {} class paired with a top-level function by the embedding \
         pass must not surface as duplication — there is no safe cross-role \
         extraction: {offenders:#?}",
        case.language
    );
    assert!(
        clusters(&report).is_empty(),
        "the role-incompatible {} pair must not form any component: {report:#}",
        case.language
    );
    assert_eq!(
        clusters_hidden(&report),
        NO_HIDDEN_COMPONENTS,
        "role incompatibility rejects the pair before suppression: {report:#}"
    );
    Ok(())
}

/// The gate must be *exercised*, not merely present: "no offending
/// cluster is visible" also passes when no role-incompatible candidate
/// ever reaches the gate. With embeddings off (the baseline the pass must
/// move) and on, the cross-role fixture reports no visible or hidden
/// component — a pair-admission rejection, not post-closure suppression —
/// and the embedding pass indexed at least one subtree before admission.
pub(crate) fn assert_role_mismatch_rejected_before_closure(case: &RoleGateCase) -> Result<()> {
    let root = fixture(case.mismatch_fixture);
    let without = report_without_embeddings(&root)?;
    let server = crate::mock_ollama::MockOllama::spawn()?;
    let with = scan_fixture_copy_with_mock(&root, &min_nodes(), server.endpoint())?;
    for (mode, report) in [("embeddings off", &without), ("embeddings on", &with)] {
        assert!(
            clusters(report).is_empty(),
            "{} `{}` must have no {mode} cross-role component: {report:#}",
            case.language,
            case.mismatch_fixture
        );
        assert_eq!(
            clusters_hidden(report),
            NO_HIDDEN_COMPONENTS,
            "{} `{}` rejects cross-role pairs before suppression: {report:#}",
            case.language,
            case.mismatch_fixture
        );
    }
    assert!(
        field(field(&with, "embedding_provenance"), "indexed_subtrees")
            .as_u64()
            .unwrap_or_default()
            >= MINIMUM_INDEXED_EMBEDDINGS,
        "{} `{}` must run embedding discovery before pair admission: {with:#}",
        case.language,
        case.mismatch_fixture
    );
    Ok(())
}

/// Scans a private copy of `fixture_root` with `--embeddings off`, the
/// baseline the embedding pass must measurably move.
fn report_without_embeddings(fixture_root: &Path) -> Result<Value> {
    let tmp = tempfile::tempdir()?;
    let scan_root = &tmp.path().join("src");
    seed(fixture_root, scan_root)?;
    run_report(scan_root, ROLE_GATE_MIN_NODES)
}

/// Over-suppression guard: two genuinely behaviour-equivalent functions
/// share one top-level role, so the gate must not hide them. They surface
/// pairing both named functions; the same-role admission is proven from
/// the rendered text (black-box), not from a bucket label.
pub(crate) fn assert_same_role_pair_surfaces(case: &RoleGateCase, endpoint: &str) -> Result<()> {
    let scan_root = fixture(case.same_role_fixture);
    let report = scan_fixture_copy_with_mock(&scan_root, &min_nodes(), endpoint)?;
    let (recursive_marker, iterative_marker) = (case.recursive_marker, case.iterative_marker);
    let surviving: Vec<&Value> = clusters(&report)
        .iter()
        .filter(|cluster| {
            occurrence_texts(&scan_root, cluster).is_ok_and(|texts| {
                texts.iter().any(|text| text.contains(recursive_marker))
                    && texts.iter().any(|text| text.contains(iterative_marker))
            })
        })
        .collect();
    assert!(
        !surviving.is_empty(),
        "two same-role behaviour-equivalent {} functions must surface \
         — the role gate must not over-suppress. Visible clusters: {:#?}",
        case.language,
        clusters(&report)
    );
    assert_pairs_both_members(&scan_root, &surviving, case)?;
    for cluster in &surviving {
        assert_structural_only_contract(cluster, case.language);
    }
    Ok(())
}

/// Visible clusters whose occurrence text covers both roles at once.
fn cross_role_pairs(
    report: &Value,
    scan_root: &Path,
    case: &RoleGateCase,
) -> Result<Vec<Vec<String>>> {
    let mut offenders = Vec::new();
    for cluster in clusters(report) {
        let texts = occurrence_texts(scan_root, cluster)?;
        let touches_class = texts.iter().any(|text| text.contains(case.class_marker));
        let touches_function = texts.iter().any(|text| text.contains(case.function_marker));
        if touches_class && touches_function {
            offenders.push(texts);
        }
    }
    Ok(offenders)
}

/// Asserts one surviving cluster covers both named members.
fn assert_pairs_both_members(
    scan_root: &Path,
    surviving: &[&Value],
    case: &RoleGateCase,
) -> Result<()> {
    let (left, right) = (case.recursive_marker, case.iterative_marker);
    let paired = surviving.iter().try_fold(false, |found, cluster| {
        let texts = occurrence_texts(scan_root, cluster)?;
        let touches_left = texts.iter().any(|text| text.contains(left));
        let touches_right = texts.iter().any(|text| text.contains(right));
        Ok::<bool, anyhow::Error>(found || (touches_left && touches_right))
    })?;
    assert!(
        paired,
        "the surviving {} same-role cluster must pair `{left}` with \
         `{right}`: {surviving:#?}",
        case.language
    );
    Ok(())
}

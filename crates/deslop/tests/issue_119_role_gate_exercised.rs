//! [CLONE-NOISE-EMBEDDING-ROLE-MISMATCH] — the role gate must be
//! *exercised*, not merely present.
//!
//! GH #119 added a role-compatibility gate: an embedding-dominant pair
//! must be role/context compatible (all classes, or all functions) before
//! closure. The `embedding_role_mismatch` suite asserts that gate, and
//! its suppression test is written as "no offending cluster is visible".
//!
//! That shape passes for two different reasons, and only one of them is
//! the gate working:
//!
//! 1. the embedding pass may propose the role-incompatible members, but
//!    pair admission rejects them before closure — the contract, or
//! 2. no role-incompatible candidate reaches the output path.
//!
//! Both outcomes must have the same external result: no visible or hidden
//! component. The same-role fixtures are genuinely Type-4 — same
//! behaviour, different text — which no content statistic can measure, so
//! those tests declare the ground truth with
//! [`MockOllama::spawn_semantic`]: the two function names form one
//! behaviour-equivalence group, lifting their cosine above the floor
//! while every other pair keeps its honest shingle cosine.

use anyhow::Result;

use crate::{
    common::{
        clone_findings,
        embeddings::scan_fixture_copy_with_mock,
        role_gate::*,
        signals::{assert_no_pair_surface_on_cluster, assert_structural_only_contract},
        *,
    },
    mock_ollama::MockOllama,
};

// The role-mismatch fixtures must actually build the class/function pairs
// the gate exists to suppress, and the gate must reject each pair before
// closure — with and without the embedding pass running.
#[test]
fn role_mismatch_pair_is_rejected_before_closure() -> Result<()> {
    for case in ROLE_GATE_CASES {
        assert_role_mismatch_rejected_before_closure(case)?;
    }
    Ok(())
}

// Over-suppression guard, per language: same-role behaviour-equivalent
// functions must survive the gate with measured embedding support.
#[test]
fn same_role_pair_surfaces_with_measured_embedding_support() -> Result<()> {
    for case in ROLE_GATE_CASES {
        let server = MockOllama::spawn_semantic(&[case.semantic_group])?;
        assert_same_role_pair_surfaces(case, server.endpoint())?;
    }
    Ok(())
}

// Control: a same-role pair that genuinely clears the embedding floor
// must stay VISIBLE. A `while` loop and a `for` loop accumulating the
// same eight running totals are duplicated code by any reading, and the
// report must say so.
//
// This asserted the `same_behavior` bucket specifically, and that is no
// longer the honest label for this pair. Measured: `structural = 0.912`,
// `embedding_cos = 0.911`, `token_jaccard = 0.555`. The shape carries
// this match at least as strongly as the model does, so
// [CLONE-BUCKETS-ROUTING] row 2 — semantic evidence *without* shape —
// does not describe it. The old expectation only held because
// `structural` was Merkle equality: the differing loop keyword rehashed
// the root, so a pair sharing 91% of its AST measured exactly 0.0 and
// fell into row 2 by default ([FUSED-SHARED-SUBTREE], gh #408).
//
// `same_behavior` reachability is still asserted end-to-end, on the two
// fixtures that are genuinely Type-4 — recursion against iteration —
// by `same_role_pair_surfaces_with_measured_embedding_support` above and
// its twin in `embedding_role_mismatch`. Both call
// `assert_same_role_pair_surfaces`,
// which requires a surviving `same_behavior` cluster. No coverage of
// that property is lost here.
//
// What this test guards is the false negative, and it guards it harder
// than before: the pair must be visible at all. It was not — until row
// 4b learned to accept embedding corroboration, two independent signals
// agreeing at 0.91 routed `loosely_similar`, which the renderer hides,
// on the strength of a 0.55 token score.
#[test]
fn same_role_pair_clearing_the_embedding_floor_stays_visible() -> Result<()> {
    let root = fixture("dart-issue-119-same-behavior-reachable");
    let server = MockOllama::spawn()?;
    let report = scan_fixture_copy_with_mock(&root, "5", server.endpoint())?;
    let surviving = clone_findings(&report);
    assert!(
        !surviving.is_empty(),
        "a same-role Dart pair measuring cosine 0.91 against structural 0.91 must \
         surface: two independent signals agree that these accumulate identically, \
         and hiding it is a false negative. Report: {report:#}"
    );
    for cluster in &surviving {
        let texts = occurrence_texts(&root, cluster)?;
        assert_eq!(
            texts.len(),
            2,
            "the accumulator clone pairs exactly the two loop bodies: {texts:#?}"
        );
        assert!(
            texts
                .iter()
                .all(|text| text.contains("stacked = stacked + carried;")),
            "both occurrences must carry the shared accumulator chain — that \
             is the behaviour they have in common: {texts:#?}"
        );
        assert!(
            texts.first() != texts.get(1),
            "the occurrences must be DIFFERENT code: byte-identical occurrences \
             belong in an identical bucket, not a near-miss one: {texts:#?}"
        );
        // [PIPELINE-CLUSTER-CLOSURE] The shape/embedding evidence is
        // pair-scoped now; the wire facts that hold the acceptance: the
        // near-miss is admitted, mass-honest and clean-surfaced, and its
        // occurrences are byte-distinct (already asserted above).
        assert_structural_only_contract(cluster, "dart #119 role gate");
        assert_no_pair_surface_on_cluster(cluster, "dart #119 role gate");
    }
    Ok(())
}

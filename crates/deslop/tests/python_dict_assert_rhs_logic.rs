//! [CLONE-NOISE-PY-DICT-ASSERT] The chained-dict assertion suppression
//! must read the **right** operand, not only the subscript chain.
//!
//! The filter earns its suppression from one claim: a nested-shape
//! assertion over a locally-built literal payload has no logic in it, so
//! two tests that rhyme are not duplication. That claim holds only while
//! the compared value is a constant.
//!
//! `assert ledger["period"]["gross"] == reconcile_amount(...)` is a
//! different statement. The right operand is executable logic, and when
//! two files carry the same call with the same six arguments that logic
//! is copy-pasted. Judging the statement on its left-hand subscript
//! chain alone reads the copy as payload noise and deletes it.
//!
//! The reach makes it worse rather than better: the filter matches every
//! `test_*` function the reported range *intersects*, so the verdict is
//! applied to the assert run, the enclosing test function, and the whole
//! module alike. One unread right operand therefore erases the
//! duplication at every fingerprint depth at once, which is why this
//! control asserts visibility rather than a particular range.

use anyhow::Result;

use crate::common::{
    signals::{assert_no_pair_surface_on_cluster, assert_structural_only_contract},
    verdict::*,
    *,
};

#[test]
fn a_computed_right_operand_is_not_payload_noise() -> Result<()> {
    let scan_root = fixture("python-dict-assert-rhs-logic");
    let report = run_report(&scan_root, 12)?;

    let visible = clusters(&report);
    assert!(
        !visible.is_empty(),
        "two pytest modules sharing a six-argument `reconcile_amount` call are \
         duplicated executable logic, not a nested-shape payload check. \
         Suppressing them as the chained-dict idiom is a false negative: the \
         predicate never looked at the operand that carries the logic. \
         report={report:#}"
    );

    let cluster = expect_cluster_spanning(
        &report,
        &["test_ledger_period.py", "test_statement_window.py"],
    )?;
    assert_eq!(
        cluster_size(cluster),
        2,
        "one occurrence per module: {cluster:#}"
    );
    assert_eq!(
        occurrence_files(cluster),
        vec!["test_ledger_period.py", "test_statement_window.py"],
        "the cluster names both source files: {cluster:#}"
    );

    let texts = occurrence_texts(&scan_root, cluster)?;
    assert!(
        texts.iter().all(|text| text.contains("reconcile_amount")),
        "every reported occurrence must contain the duplicated call — that \
         call is the reason the cluster is real: {texts:#?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("ledger"))
            && texts.iter().any(|text| text.contains("statement")),
        "both sides of the duplication are reported, not one: {texts:#?}"
    );

    let duplicated_loc = duplicated_loc(&report);
    assert!(
        duplicated_loc >= 4,
        "the duplicated call spans multiple lines in both files and must be \
         counted in the metrics: duplicated_loc={duplicated_loc}, report={report:#}"
    );

    // [PIPELINE-CLUSTER-CLOSURE] The shape axis is pair-scoped; the wire
    // facts that hold the acceptance: the cluster is admitted, mass-honest
    // and clean-surfaced.
    assert_structural_only_contract(cluster, "python dict assert rhs");
    assert_no_pair_surface_on_cluster(cluster, "python dict assert rhs");
    Ok(())
}

/// The same two tests without their module docstrings. Only then does the
/// reported range sit inside the test function, where the payload rule of
/// [CLONE-NOISE-PY-DICT-FIXTURE] reads its differing keys.
#[test]
fn the_copy_is_whole_without_module_docstrings() -> Result<()> {
    const LAST_LINE: u64 = 8;
    let report = run_report(&fixture("python-dict-assert-rhs-logic-bare"), 12)?;
    let found = clusters(&report);
    let copy = found
        .first()
        .ok_or_else(|| anyhow::anyhow!("nothing reported: {report:#}"))?;
    assert_eq!(
        occurrence_files(copy),
        vec!["test_ledger_period.py", "test_statement_window.py"],
        "{copy:#}"
    );
    for occurrence in occurrences(copy) {
        assert_eq!(
            field(occurrence, "start_line").as_u64(),
            Some(1),
            "{copy:#}"
        );
        assert_eq!(
            field(occurrence, "end_line").as_u64(),
            Some(LAST_LINE),
            "{copy:#}"
        );
    }
    assert_eq!(clusters_hidden(&report), 0, "{report:#}");
    Ok(())
}

/// `== pytest.approx(12.5)` wraps one value and computes nothing, so two
/// unrelated payload tests that expect one stay suppressed.
/// `str(user.id)` and `now()` are the same; a second input is not.
#[test]
fn a_call_that_wraps_one_value_is_not_logic() -> Result<()> {
    const WRAPPED: &str = "pytest.approx(12.5, rel=0.01)";
    const FILES: [&str; 2] = ["test_invoice.py", "test_parcel.py"];
    let origin = fixture("python-dict-fixture-wrapped-value");
    for (expected, findings) in [
        (WRAPPED, 0),
        ("str(client.id)", 0),
        ("clock.now()", 0),
        ("[pytest.approx(12.5), str(client.id)]", 0),
        ("reconcile(client.rows, 0.1, 2)", 1),
        ("total(client.rows[0].net)", 1),
    ] {
        let workspace = tempfile::tempdir()?;
        for file in FILES {
            let source = std::fs::read_to_string(origin.join(file))?
                .replace(WRAPPED, expected)
                .replace("pytest.approx(7.25, rel=0.01)", expected);
            std::fs::write(workspace.path().join(file), source)?;
        }
        let report = run_report(workspace.path(), 12)?;
        assert_eq!(clusters(&report).len(), findings, "{expected}: {report:#}");
        if findings == 0 {
            assert_fully_suppressed(&report, 1);
        } else {
            let copy = expect_cluster_spanning(&report, &FILES)?;
            assert_eq!(occurrences(copy).len(), FILES.len(), "{expected}: {copy:#}");
        }
    }
    Ok(())
}

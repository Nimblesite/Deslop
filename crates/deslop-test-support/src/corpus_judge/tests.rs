//! [CORPUS-REPORT-CHECKS] A check with nothing curated is unasserted.

use std::time::Duration;

use serde_json::{json, Value};

use super::{Judged, Scan, DETERMINISM_CHECK, GATE_CHECKS};
use crate::{
    corpus::{Baseline, Failure},
    corpus_measure::{HostLoad, ProcessCost},
    corpus_score::checks::CheckOutcome,
};

const REPO: &str = "nest";
const RUN_NAME: &str = "corpus_nest_typescript";
/// The checks that read a curated list or rule, in gate order.
const CURATED_CHECKS: [&str; 5] = [
    "recall",
    "recall_quality",
    "precision",
    "boilerplate_rank",
    "type2_recall",
];

/// What a scan of `manifest` records, given `failures`.
fn recorded(kind: Scan, manifest: &Value, failures: &[Failure]) -> CheckOutcome {
    let cost = ProcessCost {
        wall: Duration::from_secs(1),
        peak_rss_mb: 1,
        cpu_seconds: 1.0,
        peak_cpu_percent: None,
        load_at_start: HostLoad {
            one_minute: 0.0,
            logical_cores: 1,
        },
    };
    Judged::new(kind, REPO, manifest, &cost)
        .record(RUN_NAME, failures, &Baseline::default())
        .checks
}

/// Each curated field turns on its own checks and no others.
#[test]
fn only_checks_with_curated_input_are_counted() {
    let files = json!(["a.ts", "b.ts"]);
    let cases: [(Value, &[&str]); 8] = [
        (json!({}), &[]),
        (
            json!({ "must_find": [], "must_find_type2": [], "must_not_cluster": [] }),
            &[],
        ),
        (json!({ "must_find": [{ "files": files }] }), &["recall"]),
        (
            json!({ "must_find": [{ "files": files, "max_rank": 3 }] }),
            &["recall", "recall_quality"],
        ),
        (
            json!({ "must_find_type2": [{ "files": files }] }),
            &["type2_recall"],
        ),
        (
            json!({ "must_find_type2": [{ "files": files, "max_rank": 3 }] }),
            &["recall_quality", "type2_recall"],
        ),
        (
            json!({ "must_not_cluster": [{ "files": files }] }),
            &["precision"],
        ),
        (json!({ "must_not_rank_first": {} }), &["boilerplate_rank"]),
    ];
    for (manifest, asserted) in cases {
        let outcome = recorded(Scan::Main, &manifest, &[]);
        let idle: Vec<&str> = CURATED_CHECKS
            .into_iter()
            .filter(|check| !asserted.contains(check))
            .collect();
        assert_eq!(outcome.unasserted, idle, "unasserted for {manifest}");
        assert_eq!(
            outcome.passed(),
            GATE_CHECKS.len().saturating_sub(idle.len()),
            "passes for {manifest}"
        );
    }
}

/// A curated check still fails, and the rescan's one check always judges.
#[test]
fn curated_failures_and_the_rescan_are_never_unasserted() {
    let manifest = json!({ "must_find": [{ "files": ["a.ts", "b.ts"] }] });
    let failures = [Failure::new("recall", "no cluster spans them")];
    let outcome = recorded(Scan::Main, &manifest, &failures);
    assert_eq!(outcome.new_failures(), 1);
    assert!(outcome.evaluated.contains(&"recall".to_owned()));
    assert_eq!(outcome.passed(), outcome.evaluated.len().saturating_sub(1));

    let rescan = recorded(Scan::Rescan, &json!({}), &[]);
    assert_eq!(rescan.evaluated, [DETERMINISM_CHECK]);
    assert_eq!(rescan.unasserted, [""; 0]);
    assert_eq!(rescan.passed(), 1);
}

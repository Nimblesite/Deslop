//! [CLONE-NOISE-PY-PYTEST-FIXTURE] A class that only groups fixtures is
//! the same scaffolding as the fixtures at module level.

use anyhow::Result;

use crate::common::{scan_dir::run_report_min_nodes, verdict::duplicated_loc, *};

/// One fixture per class, then two, each beside unrelated code.
const FIXTURES: [&str; 2] = [
    "python-fixture-only-classes",
    "python-fixture-only-classes-pair",
];
const MIN_NODES: [&str; 2] = ["12", "30"];
const HIDDEN_CLUSTERS: u64 = 1;

#[test]
fn classes_of_fixtures_are_not_duplication() -> Result<()> {
    for name in FIXTURES {
        for min_nodes in MIN_NODES {
            let report = run_report_min_nodes(&fixture(name), min_nodes)?;
            assert_eq!(
                cluster_count(&report),
                0,
                "{name} at {min_nodes}: {report:#}"
            );
            assert_eq!(
                clusters_hidden(&report),
                HIDDEN_CLUSTERS,
                "{name}: {report:#}"
            );
            assert_eq!(duplicated_loc(&report), 0, "{name}: {report:#}");
        }
    }
    Ok(())
}

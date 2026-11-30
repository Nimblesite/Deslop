//! A signer a test re-implements to check the production one is a copy of
//! it, and is reported. Whether the repetition is wanted is the project's
//! call, made with an exclusion, never a verdict the detector reaches from
//! the names in the code ([CLONE-NOISE-PY-INDEPENDENT-VERIFIER], GH #114,
//! GH #667).

use anyhow::Result;
use serde_json::Value;

use crate::common::*;

/// The node floor the five-line signers are judged at.
const JWT_MIN_NODES: u32 = 10;
const NEARLY_IDENTICAL_KIND: &str = "nearly_identical";
/// The production signer and the two test copies of it.
const SIGNERS: [(&str, u64, u64); 3] = [
    ("src/agent_backend/agent_workspace/jwt_minter.py", 6, 10),
    ("tests/test_agent_workspace_coverage.py", 6, 10),
    ("tests/test_fly_host.py", 6, 10),
];
/// The two test modules, copies of each other from top to bottom.
const TEST_MODULES: [(&str, u64, u64); 2] = [
    ("tests/test_agent_workspace_coverage.py", 1, 15),
    ("tests/test_fly_host.py", 1, 15),
];

/// Each occurrence's path and line span, in report order.
fn located(cluster: &Value) -> Result<Vec<(&str, u64, u64)>> {
    occurrences(cluster)
        .iter()
        .map(|occurrence| {
            Ok((
                occurrence_path(occurrence)?,
                occurrence["start_line"].as_u64().unwrap_or_default(),
                occurrence["end_line"].as_u64().unwrap_or_default(),
            ))
        })
        .collect()
}

#[test]
fn hs256_signer_repeated_in_test_modules_is_reported() -> Result<()> {
    let report = run_report(
        &fixture("python-jwt-independent-verification"),
        JWT_MIN_NODES,
    )?;
    let found = clusters(&report);
    let expected: [&[(&str, u64, u64)]; 2] = [&SIGNERS, &TEST_MODULES];
    assert_eq!(found.len(), expected.len(), "{report:#}");
    for ((cluster, copies), rank) in found.iter().zip(expected).zip(1_u64..) {
        assert_eq!(cluster["rank"].as_u64(), Some(rank), "{cluster:#}");
        assert_eq!(
            cluster["kind"].as_str(),
            Some(NEARLY_IDENTICAL_KIND),
            "{cluster:#}"
        );
        assert_eq!(located(cluster)?, copies.to_vec(), "{cluster:#}");
    }
    Ok(())
}

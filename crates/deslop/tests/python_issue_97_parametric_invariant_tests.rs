//! E2E regression for GH #97 [CLONE-NOISE-PY-PARAMETRIC-INVARIANT-TESTS].
//!
//! `def test_register_<variant>()` style tests assert the same invariant
//! against each value of an enum discriminator. After identifier
//! normalisation the bodies collapse to identical Type-2 clones, but
//! each test name records a distinct spec assertion: collapsing them
//! into one cluster would silently lose coverage granularity. Bodies
//! that vary only by enum-style identifier access (`X.K8S` vs
//! `X.DOCKER`) inside `test_*` functions must be dropped.

use crate::common::{negative_pin::assert_no_matching_summaries, *};

#[test]
fn parametric_enum_invariant_tests_do_not_cluster() -> Result<()> {
    assert_no_matching_summaries(
        "python-issue-97-parametric-invariant-tests",
        4,
        |text| text.contains("register_host(") || text.contains("register_dispatcher("),
        "`test_register_<variant>` bodies varying only by enum member access must not surface as duplicates — each test name is its own spec assertion",
    )
}

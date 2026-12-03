//! [EXIT-CODES-KINDS] Human verdicts agree with a kind-only CLI failure.

use super::*;

#[test]
fn kind_only_failure_is_visible_in_text_and_colors_the_html_banner() -> Result<()> {
    let breaching = kind_limit_line(IDENTICAL_KIND, IDENTICAL_KIND_BEACHING_LIMIT);
    let (json, rendered) = run_kind_limited(&[&breaching], &[], THRESHOLD_BREACH_EXIT_CODE)?;
    assert_kind_threshold(&json, IDENTICAL_KIND, CONFIG_SOURCE, true);
    assert_threshold(&json, NO_SOURCE, false);
    assert_contains(
        &rendered.txt,
        "Identical code threshold:",
        "a kind-only gate is visible in text",
    );
    assert_contains(
        &rendered.html,
        "metrics-banner metrics-banner--breached",
        "HTML cannot claim a passing run when a kind gate failed",
    );
    assert_contains(
        &rendered.html,
        "Identical code threshold",
        "the HTML verdict names the kind that failed",
    );
    Ok(())
}

#[test]
fn kind_only_failure_colors_html_when_the_total_gate_passes() -> Result<()> {
    let breaching = kind_limit_line(IDENTICAL_KIND, IDENTICAL_KIND_BEACHING_LIMIT);
    let (json, rendered) = run_kind_limited(
        &[&breaching],
        &[FAIL_OVER_FLAG, PERMISSIVE_THRESHOLD],
        THRESHOLD_BREACH_EXIT_CODE,
    )?;
    assert_kind_threshold(&json, IDENTICAL_KIND, CONFIG_SOURCE, true);
    assert_threshold(&json, CLI_SOURCE, false);
    assert_contains(
        &rendered.html,
        "metrics-banner metrics-banner--breached",
        "a passing total cannot hide a failed kind gate",
    );
    Ok(())
}

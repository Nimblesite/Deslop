//! [LANG-CAND-BASH] Bash goes through the same CLI as every language.

use super::c::{require_cluster_with_spans, spans_in};
use super::*;

const OPERATORS_FIXTURE: &str = "bash-operators";
const OPERATORS_MIN_NODES: &str = "8";
const OPERATORS_FIRST: &str = "require_file.sh";
const OPERATORS_SECOND: &str = "require_dir.sh";
/// The two `local` rows both functions open with, byte for byte.
const OPERATORS_SHARED_LOCALS: (u64, u64) = (4, 5);
/// The row each loop opens on: `while … -gt` in one file, `until … -lt` in
/// the other.
const OPERATORS_LOOP_ROW: u64 = 6;
const LAYOUT_FIXTURE: &str = "bash-layout";
const LAYOUT_MIN_NODES: &str = "8";
/// `purge_stale` written on six rows with `;` separators.
const LAYOUT_COMPACT: (&str, (u64, u64)) = ("compact.sh", (2, 7));
/// The same function with one statement per row.
const LAYOUT_SPREAD: (&str, (u64, u64)) = ("spread.sh", (2, 20));
/// Buckets that count a pair as a duplicate ([METRICS-TOTAL-COUNTED]).
const DUPLICATE_KINDS: [&str; 2] = ["identical", "nearly_identical"];

// [LANG-CAND-BASH] [PIPELINE-NORMALIZE-AST-OPERATOR] Two functions with the
// same names and the same shape that do opposite things: `while … -gt`
// against `until … -lt`, `-f` against `-d`, `&&` against `||`, `>` against
// `>>`, `- 1` against `+ 1`. The two `local` rows they really share are
// reported; nothing reaches the loop.
#[test]
fn bash_operator_swaps_are_never_reported_as_the_same_code() -> Result<()> {
    let json = run_min_nodes(OPERATORS_FIXTURE, OPERATORS_MIN_NODES)?;
    assert_eq!(
        files_analysed(&json)?,
        TYPE2_EXPECTED_FILES_ANALYSED,
        "both shell scripts must be analysed"
    );
    let clusters = report_clusters(&json)?;
    require_cluster_with_spans(
        &clusters,
        (OPERATORS_FIRST, OPERATORS_SHARED_LOCALS),
        (OPERATORS_SECOND, OPERATORS_SHARED_LOCALS),
    )?;
    for cluster in &clusters {
        for file in [OPERATORS_FIRST, OPERATORS_SECOND] {
            for (start, end) in spans_in(cluster, file) {
                assert!(
                    !(start..=end).contains(&OPERATORS_LOOP_ROW),
                    "{file}:{start}-{end} claims the loop, whose operators all differ: \
                     {cluster:#}"
                );
            }
        }
    }
    Ok(())
}

// [LANG-CAND-BASH-OPERATORS] Layout is not behaviour: the `;`, `do`, `then`
// and newlines of a loop are framing, so a function written on one row per
// loop and the same function written one statement per row are one clone
// covering each function whole.
#[test]
fn a_reformatted_shell_function_is_still_the_same_function() -> Result<()> {
    let json = run_min_nodes(LAYOUT_FIXTURE, LAYOUT_MIN_NODES)?;
    let clusters = report_clusters(&json)?;
    require_cluster_with_spans(&clusters, LAYOUT_COMPACT, LAYOUT_SPREAD)?;
    let whole = clusters
        .iter()
        .find(|cluster| spans_in(cluster, LAYOUT_SPREAD.0).contains(&LAYOUT_SPREAD.1))
        .and_then(|cluster| cluster.get("kind").and_then(Value::as_str));
    assert!(
        whole.is_some_and(|kind| DUPLICATE_KINDS.contains(&kind)),
        "a reformatted copy must count as a duplicate, got kind {whole:?}"
    );
    Ok(())
}

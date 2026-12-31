//! [LANG-CAND-BASH] Bash goes through the same CLI as every language.

use super::c::{require_cluster_with_spans, spans_in};
use super::*;

const SMALL_FIXTURE: &str = "bash-small";
const SMALL_MIN_NODES: &str = "10";
const SMALL_FIRST: &str = "deploy.sh";
const SMALL_SECOND: &str = "backup.sh";
const TYPE3_FIXTURE: &str = "bash-type3";
const TYPE3_MIN_NODES: &str = "8";
const TYPE3_FIRST: &str = "rotate.sh";
const TYPE3_SECOND: &str = "compress.sh";
const DISSIMILAR_FIXTURE: &str = "bash-dissimilar-functions";
const DISSIMILAR_MIN_NODES: &str = "8";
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
/// Buckets that count a pair as a duplicate ([METRICS-DUPLICATION]).
const DUPLICATE_KINDS: [&str; 2] = ["identical", "nearly_identical"];
const LANGUAGE_LABEL: &str = "Bash";
const LANGUAGE_ID: &str = "bash";

// [LANG-CAND-BASH] Type-2: the same upload function with every variable
// and the function itself renamed.
#[test]
fn detects_type2_clone_in_bash_fixture() -> Result<()> {
    let json = run_min_nodes(SMALL_FIXTURE, SMALL_MIN_NODES)?;
    let cluster = require_type2_cluster(&json, SMALL_FIRST, SMALL_SECOND)?;
    for occurrence in require_array(&cluster, "/occurrences", "Bash Type-2 cluster")? {
        assert_eq!(
            occurrence.get("language").and_then(Value::as_str),
            Some(LANGUAGE_ID),
            "every occurrence carries the Bash parser identity: {occurrence}"
        );
    }
    Ok(())
}

// [FUSED-SIGNALS-THREE-LAYER] Type-3: `compress.sh` adds a `chmod` to the
// loop body `rotate.sh` runs.
#[test]
fn detects_type3_clone_in_bash_fixture() -> Result<()> {
    let json = run_min_nodes(TYPE3_FIXTURE, TYPE3_MIN_NODES)?;
    assert_eq!(
        files_analysed(&json)?,
        TYPE2_EXPECTED_FILES_ANALYSED,
        "the bash-type3 fixture is a two-file pair"
    );
    let clusters = report_clusters(&json)?;
    let cluster = require_cluster_spanning(&clusters, TYPE3_FIRST, TYPE3_SECOND)?;
    assert_type3_signals(&fixture(TYPE3_FIXTURE), cluster, LANGUAGE_LABEL)
}

// Zero-false-positive guard: a `curl` probe with a `case` ladder against a
// `git` pipeline with a `while read` loop. Never paired.
#[test]
fn dissimilar_bash_functions_across_files_stay_in_separate_clusters() -> Result<()> {
    let json = run_min_nodes(DISSIMILAR_FIXTURE, DISSIMILAR_MIN_NODES)?;
    assert_eq!(
        files_analysed(&json)?,
        TYPE2_EXPECTED_FILES_ANALYSED,
        "both shell scripts must be analysed"
    );
    assert_every_cluster_single_file(&json, LANGUAGE_LABEL)
}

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

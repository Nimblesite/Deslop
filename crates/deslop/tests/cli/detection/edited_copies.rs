//! A copy edited in one place is still a copy. Three noise filters proved
//! "these are unrelated" from a single difference between members, so one
//! edited value, one added keyword or one renamed field hid the whole copy
//! ([CLONE-NOISE-CONSTANT-TABLE], [CLONE-NOISE-PY-KWARGS-CTOR],
//! [CLONE-NOISE-TS-DATA-SHAPE]). Emptying a string is one edited value too:
//! an empty literal is still a literal ([PIPELINE-NORMALIZE-AST]).

use super::*;

const FIXTURE: &str = "edited-copies";
/// The constructor call and the interface are short; the floor they are
/// judged at.
const SMALL_MIN_NODES: &str = "10";
const TABLE_MIN_NODES: &str = "30";

const EDITED: [Copied; 4] = [
    Copied {
        folder: "rust-table",
        min_nodes: TABLE_MIN_NODES,
        occurrences: [("table_first.rs", 1, 12), ("table_second.rs", 1, 12)],
        why: "a 50-entry table copied with one entry edited is a copy",
    },
    Copied {
        folder: "python-kwargs",
        min_nodes: SMALL_MIN_NODES,
        occurrences: [
            ("construct_first.py", 1, 23),
            ("construct_second.py", 1, 24),
        ],
        why: "a 20-keyword constructor call copied with one keyword added is a copy",
    },
    Copied {
        folder: "ts-interface",
        min_nodes: SMALL_MIN_NODES,
        occurrences: [("checkout_props.ts", 2, 15), ("payment_props.ts", 2, 15)],
        why: "an interface copied with one field renamed is a copy",
    },
    Copied {
        folder: "go-empty-raw-string",
        min_nodes: TABLE_MIN_NODES,
        occurrences: [("base_name_test.go", 4, 15), ("base_test.go", 4, 15)],
        why: "a test table copied with one expected string emptied is a copy",
    },
];

#[test]
fn edited_copies_are_reported() -> Result<()> {
    assert_copies_reported(FIXTURE, &EDITED)
}

const LOOKALIKE_FIXTURE: &str = "renamed-copy-beside-lookalike";
/// The two tests that differ only in their names, read from the fixture.
const LOOKALIKE_COPY: [(&str, u64, u64); COPIES] = [
    ("ShapeReportTests.cs", 5, 19),
    ("ShapeReportTests.cs", 21, 35),
];

// [CLONE-NOISE-LITERAL-VARIATION-CALLS] Two tests render the same object and
// assert the same text; a third renders another object and asserts other
// text. The third varies its literal, the first two do not, so the pair is a
// copy whatever joins its cluster.
#[test]
fn a_renamed_copy_survives_a_lookalike_asserting_other_text() -> Result<()> {
    let json = run_min_nodes(LOOKALIKE_FIXTURE, TABLE_MIN_NODES)?;
    let clusters = report_clusters(&json)?;
    let copy = clusters
        .iter()
        .find(|cluster| located(cluster) == LOOKALIKE_COPY.to_vec())
        .ok_or_else(|| anyhow::anyhow!("the renamed copy is not reported: {json}"))?;
    assert_eq!(field(copy, "kind").as_str(), Some(COPY_KIND), "{copy:#}");
    Ok(())
}

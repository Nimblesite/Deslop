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

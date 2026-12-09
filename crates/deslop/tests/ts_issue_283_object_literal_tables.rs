//! gh #283 — unrelated object-literal tables are not one clone
//! ([CLONE-NOISE-CONSTANT-TABLE]).
//!
//! Reported against `Nimblesite/typeDiagram` as the repository's #1
//! offender: seventeen occurrences at `structural = 0.36,
//! token_jaccard = 1.00, fused = 1.00`, pooling directional language
//! scalar maps, render themes, a syntax-highlight expectation and TDBIN
//! error metadata. They differ in meaning, in key and value semantics,
//! and in ownership; extracting one shared implementation would couple
//! independent converters to unrelated modules.
//!
//! `ecmascript::is_ecmascript_data_shape_cluster` already covered the
//! **type**-level spelling of this shape — a run of
//! `property_signature` members. A `const` bound to an object literal is
//! the same argument one level down, and it now goes through the same
//! language-agnostic rule as Rust `const` and Python `NAME =`.
//!
//! The fixture stages three unrelated tables and a byte-identical
//! `settleLedger` pair. Suppressing the tables must not touch the pair.

use anyhow::Result;

use crate::common::negative_pin::{run_suppressed_pin, SuppressedFamily, SuppressedPinCase};

/// Exact suppression contract for the three unrelated tables and control clone.
const CASE: SuppressedPinCase<'static> = SuppressedPinCase {
    fixture_name: "ts-issue-283-object-literal-tables",
    min_nodes: 8,
    label: "gh #283 object-literal table family",
    pin: SuppressedFamily {
        family_files: &["theme.ts", "rust_scalars.ts", "tdbin_errors.ts"],
        control_files: &["control_clone_a.ts", "control_clone_b.ts"],
        control_loc: 22,
        files_analysed: 5,
    },
};

// [CLONE-NOISE-CONSTANT-TABLE] gh #283.
#[test]
fn unrelated_object_literal_tables_are_suppressed_while_a_real_clone_survives() -> Result<()> {
    let _report = run_suppressed_pin(&CASE)?;
    Ok(())
}

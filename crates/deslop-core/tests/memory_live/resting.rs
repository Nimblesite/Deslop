//! [LSH-SIGNATURE-SLOT-CODES] What a resting session holds per function.
//!
//! A signature is 128 slots, and it is most of what a session keeps for each
//! fingerprint. The workspace is many functions that differ in structure, so
//! almost every fingerprint has a signature of its own and sharing equal ones
//! saves nothing: only the size of a slot moves the figure.

use std::fmt::Write as _;

use anyhow::{Context, Result};
use deslop_core::{embedding::test_support::StubProvider, live::AnalysisSession};

use super::{apply, MeasuredWorkspace, ALLOCATOR, MIN_NODES};

/// Files in the workspace.
const FILES: u32 = 8;
/// Functions per file.
const FUNCTIONS: u32 = 24;
/// Statement shapes a function's body draws from.
const SHAPES: [&str; 6] = [
    "if value > 3:\n        total = total + value",
    "for item in values:\n        total += item.size",
    "while total < limit:\n        total = total * 2",
    "total = max(total, min(value, limit))",
    "values.append((total, value))",
    "limit = [entry for entry in values if entry]",
];
/// Statements per function.
const STATEMENTS: u32 = 7;
/// Most heap a resting session may hold per function. Two-byte slots take
/// about 22,500 bytes here; four-byte slots took 29,900.
const MAX_BYTES_PER_FUNCTION: usize = 25_000;

/// One file of functions, each a different sequence of statement shapes.
fn source(file: u32) -> String {
    let mut text = String::new();
    for function in 0..FUNCTIONS {
        let _head = writeln!(
            text,
            "def step_{file}_{function}(values, value, limit, total):"
        );
        let mut order = file
            .wrapping_mul(FUNCTIONS)
            .wrapping_add(function)
            .wrapping_mul(0x9E37_79B1);
        for _ in 0..STATEMENTS {
            let shape = usize::try_from(order)
                .unwrap_or(0)
                .checked_rem(SHAPES.len());
            let statement = shape.and_then(|at| SHAPES.get(at)).unwrap_or(&"pass");
            let _body = writeln!(text, "    {statement}");
            order = order.rotate_right(5).wrapping_mul(0x0100_0193);
        }
        let _tail = writeln!(text, "    return total\n");
    }
    text
}

#[test]
fn a_resting_session_holds_no_more_than_short_slot_codes_need() -> Result<()> {
    let workspace = MeasuredWorkspace::new()?;
    let root = workspace.root();
    let name = |file: u32| format!("steps_{file}.py");
    for file in 0..FILES {
        std::fs::write(root.join(name(file)), source(file))?;
    }
    let baseline = ALLOCATOR.current_usage();
    let provider = std::sync::Arc::new(StubProvider::new());
    let mut session = AnalysisSession::new(root.to_path_buf(), MIN_NODES, false, None, provider)
        .context("session")?;
    let clusters = session.report().clusters.len();
    for file in [0, FILES / 2, FILES - 1] {
        std::fs::write(root.join(name(file)), source(file + FILES))?;
        apply(&mut session, root, &[&name(file)])?;
        std::fs::write(root.join(name(file)), source(file))?;
        apply(&mut session, root, &[&name(file)])?;
    }
    assert_eq!(session.report().clusters.len(), clusters, "same workspace");
    let held = ALLOCATOR.current_usage().saturating_sub(baseline);
    let functions = usize::try_from(FILES * FUNCTIONS)?;
    let each = held / functions;
    assert!(
        each <= MAX_BYTES_PER_FUNCTION,
        "{held} bytes over {functions} functions is {each} each, past {MAX_BYTES_PER_FUNCTION}"
    );
    drop(workspace);
    Ok(())
}

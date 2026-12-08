//! Regression test for GH #336 stack overflow on deep ASTs.

use anyhow::Result;
use deslop_core::{
    ast::{ByteRange, NormalizedNode},
    lang::shared::MAX_AST_DEPTH,
    state::{FileId, FileRegistry},
};

/// Builds a `depth`-deep chain of single-child nodes.
fn deep_chain(depth: usize, file_id: FileId) -> NormalizedNode {
    let mut current = NormalizedNode {
        kind: "leaf",
        children: Vec::new(),
        byte_range: ByteRange { start: 0, end: 1 },
        file_id,
    };
    for level in 1..depth {
        current = NormalizedNode {
            kind: "node",
            children: vec![current],
            byte_range: ByteRange {
                start: 0,
                end: level.saturating_add(1),
            },
            file_id,
        };
    }
    current
}

/// Stack of the thread that drops a deep tree.
const DROP_STACK_BYTES: usize = 256 * 1024;
/// Stack of the thread that walks a tree at the full admitted depth.
const WALK_STACK_BYTES: usize = 1024 * 1024;
/// Depth of the tree whose drop must stay iterative.
const DROP_DEPTH: usize = 5000;

/// Runs `work` on one thread whose stack is `stack_bytes`. An overflow aborts
/// the test process, so a returned value proves the work fitted. A one-thread
/// pool keeps the crate inside the thread gate ([DECISION-WORKER-POOL]).
fn on_stack<T: Send>(stack_bytes: usize, work: impl FnOnce() -> T + Send) -> Result<T> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .stack_size(stack_bytes)
        .build()?;
    Ok(pool.install(work))
}

/// Registers one path and hands back its id.
fn file_id() -> FileId {
    let mut registry = FileRegistry::new();
    registry.register(std::path::PathBuf::from("deep.fs"))
}

#[test]
fn test_deep_normalized_node_drop_does_not_overflow_stack() -> Result<()> {
    let current = deep_chain(DROP_DEPTH, file_id());
    on_stack(DROP_STACK_BYTES, move || drop(current))
}

/// The depth guard is only a guard if the walks it admits actually survive
/// the smallest stack they run on.
///
/// This replaces an assertion that `MAX_AST_DEPTH <= 200`. That pinned a
/// number, not a behaviour: it passed whether or not the walks overflowed,
/// and it was satisfied by capping the guard at 150 — which bought stack
/// safety by skipping 36 real files in `dotnet/fsharp`, trading a crash for
/// silent false negatives. Hashing is iterative now, so the walks are
/// exercised at the full admitted depth on a 1 MB stack instead.
#[test]
fn walks_at_max_ast_depth_survive_a_1mb_stack() -> Result<()> {
    let root = deep_chain(MAX_AST_DEPTH, file_id());

    let (fingerprint_count, _sibling_count) = on_stack(WALK_STACK_BYTES, move || {
        let fingerprints = deslop_core::fingerprint::collect_fingerprints(&root, 2);
        let siblings = deslop_core::sibling::collect_sibling_fingerprints(&root, 2);
        (fingerprints.len(), siblings.len())
    })?;

    // Every node but the leaf roots a subtree of >= 2 nodes, so the walk must
    // have reached the bottom rather than bailing out part-way.
    assert_eq!(
        fingerprint_count,
        MAX_AST_DEPTH.saturating_sub(1),
        "expected one fingerprint per non-leaf node at depth {MAX_AST_DEPTH}"
    );
    Ok(())
}

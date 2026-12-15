//! [PIPELINE-FINGERPRINT-MERKLE-TABLE] One hashing pass per tree: the
//! table, the index and the window pass that reads them answer exactly
//! what re-hashing a subtree answers, and cost one digest per node.

mod windows;

use std::path::PathBuf;

use super::{MerkleIndex, MerkleTable, NodeHasher, MERKLE_INDEX_MIN_NODES};
use crate::{
    ast::{ByteRange, NormalizedNode},
    fingerprint::{subtree_hash, HashScratch},
    lang::{python, rust_lang, typescript, LanguageParser},
    state::{FileId, FileRegistry},
};

/// Two imports, then two functions with loops and branches.
const PYTHON_SOURCE: &str = "\
import os
import sys

def total(values, floor):
    result = 0
    for value in values:
        if value > floor:
            result = result + value * 2
        else:
            result = result - 1
    return result

def describe(name, count):
    label = name.strip().lower()
    if count > 10:
        label = label + \"!\"
    print(label, count)
    return {\"name\": label, \"count\": count}
";

/// Two functions over a slice, each a loop with a nested statement.
const RUST_SOURCE: &str = "\
use std::collections::HashMap;

fn tally(words: &[&str]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for word in words {
        let entry = counts.entry((*word).to_owned()).or_insert(0);
        *entry += 1;
    }
    counts
}

fn longest(words: &[&str]) -> Option<usize> {
    let mut best = None;
    for word in words {
        if word.len() > best.unwrap_or(0) {
            best = Some(word.len());
        }
    }
    best
}
";

/// One exported function of three statements.
const TYPESCRIPT_SOURCE: &str = "\
export function clamp(value: number, low: number, high: number): number {
  if (value < low) {
    return low;
  }
  if (value > high) {
    return high;
  }
  return value;
}
";

/// A parser, the language id it registers under, and a source for it.
type Fixture = (&'static dyn LanguageParser, &'static str, &'static str);

/// Real trees from three grammars.
fn fixtures() -> [Fixture; 3] {
    [
        (&python::PARSER, "python", PYTHON_SOURCE),
        (&rust_lang::PARSER, "rust", RUST_SOURCE),
        (&typescript::PARSER, "typescript", TYPESCRIPT_SOURCE),
    ]
}

/// The one file every fixture tree lives in.
fn file() -> FileId {
    FileRegistry::new().register(PathBuf::from("fixture"))
}

/// Parses `source` into a normalised tree.
fn parse(parser: &dyn LanguageParser, source: &str) -> Result<NormalizedNode, String> {
    parser
        .parse_and_normalize(source.as_bytes(), file())
        .map_err(|error| format!("the fixture must parse: {error}"))
}

/// Every node of `root`, parents before children, children left to right.
fn preorder(root: &NormalizedNode) -> Vec<&NormalizedNode> {
    let mut nodes = Vec::new();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        nodes.push(node);
        pending.extend(node.children().iter().rev());
    }
    nodes
}

/// The hash a from-scratch walk of `node` gives: the reference for every
/// table and index answer.
fn rehashed(node: &NormalizedNode) -> [u8; 32] {
    subtree_hash(node, &mut HashScratch::default())
}

/// A hand-placed node of `kind` over `start..end`.
fn node(
    kind: &'static str,
    start: usize,
    end: usize,
    children: Vec<NormalizedNode>,
) -> NormalizedNode {
    NormalizedNode::new(kind, children, ByteRange { start, end }, file())
}

/// A node of `kind` over `leaves` one-byte leaves from `start`: its mass is
/// `leaves + 1`, and its identical leaves form no window of their own.
fn bush(kind: &'static str, start: usize, leaves: usize) -> NormalizedNode {
    let end = start.saturating_add(leaves);
    let children = (start..end)
        .map(|at| node("leaf", at, at.saturating_add(1), Vec::new()))
        .collect();
    node(kind, start, end, children)
}

/// A zero-width node of `kind` at `at` over `leaves` zero-width leaves.
fn zero_width_bush(kind: &'static str, at: usize, leaves: usize) -> NormalizedNode {
    let children = (0..leaves)
        .map(|_| node("leaf", at, at, Vec::new()))
        .collect();
    node(kind, at, at, children)
}

#[test]
fn the_table_holds_every_subtree_hash_at_its_preorder_position() -> Result<(), String> {
    for (parser, language, source) in fixtures() {
        let tree = parse(parser, source)?;
        let table = MerkleTable::of(&tree);
        let nodes = preorder(&tree);
        assert_eq!(nodes.len(), tree.subtree_node_count(), "{language}");
        assert!(
            nodes.len() > MERKLE_INDEX_MIN_NODES * 2,
            "{language}: the fixture holds large and small subtrees alike"
        );
        assert_eq!(
            table.digests(),
            nodes.len(),
            "{language}: one digest per node"
        );
        for (position, node) in nodes.iter().enumerate() {
            assert_eq!(
                table.hash(position),
                Some(rehashed(node)),
                "{language}: position {position}, a {}",
                node.kind
            );
        }
        assert_eq!(
            table.hash(nodes.len()),
            None,
            "{language}: nothing past the last node"
        );
    }
    Ok(())
}

#[test]
fn the_index_answers_every_large_subtree_and_no_small_one() -> Result<(), String> {
    for (parser, language, source) in fixtures() {
        let tree = parse(parser, source)?;
        let index = MerkleIndex::of(&tree);
        let mut indexed = NodeHasher::new(Some(&index));
        let mut large = 0_usize;
        for node in preorder(&tree) {
            let expected = rehashed(node);
            let is_large = node.subtree_node_count() >= MERKLE_INDEX_MIN_NODES;
            large += usize::from(is_large);
            assert_eq!(
                index.hash_of(node),
                is_large.then_some(expected),
                "{language}: a {} of {} nodes",
                node.kind,
                node.subtree_node_count()
            );
            assert_eq!(
                indexed.hash(node),
                expected,
                "{language}: the hasher never differs"
            );
        }
        assert!(
            large > 2,
            "{language}: the fixture has several large subtrees"
        );
        assert_eq!(
            index.len(),
            large,
            "{language}: one entry per large subtree"
        );
        assert!(!index.is_empty(), "{language}");
        assert!(
            index.len() * 2 < tree.subtree_node_count(),
            "{language}: the index is sparse"
        );
    }
    Ok(())
}

/// Builds a block holding two zero-width bushes at byte 4.
fn twin_block(first: &'static str, second: &'static str, leaves: usize) -> NormalizedNode {
    node(
        "block",
        0,
        9,
        vec![
            zero_width_bush(first, 4, leaves),
            zero_width_bush(second, 4, leaves),
        ],
    )
}

/// Indexes `tree` and returns its two expected children.
fn indexed_pair<'a>(
    tree: &'a NormalizedNode,
    expected: &str,
) -> Result<(MerkleIndex, &'a NormalizedNode, &'a NormalizedNode), String> {
    let index = MerkleIndex::of(tree);
    let [first, second] = tree.children() else {
        return Err(expected.to_owned());
    };
    Ok((index, first, second))
}

#[test]
fn twins_sharing_a_span_and_a_mass_are_answered_only_when_they_agree() -> Result<(), String> {
    let leaves = MERKLE_INDEX_MIN_NODES;
    let differing = twin_block("alpha", "beta", leaves);
    let (index, alpha, beta) = indexed_pair(&differing, "the fixture has two differing twins")?;
    assert_ne!(rehashed(alpha), rehashed(beta), "the twins differ in kind");
    assert_eq!(
        index.hash_of(alpha),
        None,
        "a span two different subtrees share is never answered"
    );
    assert_eq!(index.hash_of(beta), None);
    assert_eq!(
        index.hash_of(&differing),
        Some(rehashed(&differing)),
        "their parent is unambiguous"
    );
    assert_eq!(index.len(), 1, "only the parent is kept");
    let mut hasher = NodeHasher::new(Some(&index));
    assert_eq!(
        hasher.hash(alpha),
        rehashed(alpha),
        "each twin is re-derived as itself"
    );
    assert_eq!(hasher.hash(beta), rehashed(beta));
    assert_eq!(
        hasher.digests(),
        (leaves + 1) * 2,
        "both twins were walked in full"
    );

    let agreeing = twin_block("alpha", "alpha", leaves);
    let (index, first, second) = indexed_pair(&agreeing, "the fixture has two agreeing twins")?;
    assert_eq!(
        index.hash_of(first),
        Some(rehashed(first)),
        "identical twins share one answer"
    );
    assert_eq!(index.hash_of(second), Some(rehashed(first)));
    assert_eq!(index.len(), 2, "the twins' one entry and their parent");
    Ok(())
}

#[test]
fn an_offset_past_the_index_width_is_rehashed_not_truncated() -> Result<(), String> {
    let past = usize::try_from(u64::from(u32::MAX) + 1).map_err(|error| error.to_string())?;
    let leaves = MERKLE_INDEX_MIN_NODES;
    let far = bush("far", past, leaves);
    let near = bush("near", 0, leaves);
    let tree = node("block", 0, past + leaves, vec![near, far]);
    let (index, near, far) = indexed_pair(&tree, "the fixture has two children")?;
    assert_eq!(
        index.hash_of(near),
        Some(rehashed(near)),
        "an offset that fits is indexed"
    );
    assert_eq!(
        index.hash_of(far),
        None,
        "an offset past 32 bits is left out"
    );
    assert_eq!(index.hash_of(&tree), None, "so is a span ending past it");
    assert_eq!(index.len(), 1);
    assert_eq!(NodeHasher::new(Some(&index)).hash(far), rehashed(far));
    Ok(())
}

#[test]
fn a_position_outside_the_table_is_rederived() {
    let tree = bush("block", 0, 3);
    let other = bush("other", 0, 5);
    let table = MerkleTable::of(&tree);
    let mut scratch = HashScratch::default();
    assert_eq!(table.hash_at(0, &tree, &mut scratch), rehashed(&tree));
    assert_eq!(scratch.digests(), 0, "a held position costs nothing");
    assert_eq!(
        table.hash_at(usize::MAX, &other, &mut scratch),
        rehashed(&other)
    );
    assert_eq!(
        scratch.digests(),
        other.subtree_node_count(),
        "a missing one is walked"
    );
}

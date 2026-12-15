//! [PIPELINE-FINGERPRINT-MERKLE-TABLE] One hashing pass per tree: the
//! table, the index and the window pass that reads them answer exactly
//! what re-hashing a subtree answers, and cost one digest per node.

use std::path::PathBuf;

use super::{MerkleIndex, MerkleTable, NodeHasher, MERKLE_INDEX_MIN_NODES};
use crate::{
    ast::{ByteRange, NormalizedNode},
    fingerprint::{
        collect_fingerprints, collect_non_boilerplate_fingerprints, subtree_hash, Fingerprint,
        HashScratch,
    },
    lang::{python, rust_lang, shared::LITERAL_KIND, typescript, LanguageParser},
    sibling::{
        collect_non_boilerplate_sibling_fingerprints, collect_sibling_fingerprints,
        collect_tree_fingerprints, window_hash_for_nodes, MAX_WINDOW_WIDTH,
    },
    state::{FileId, FileRegistry},
    tokens::{resolve_fingerprint_nodes, resolve_with},
};

/// Every subtree and every window is a candidate.
const EVERY_SUBTREE: usize = 1;
/// A floor that keeps only windows of several statements.
const WINDOW_FLOOR: usize = 8;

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

/// `(start, end, node_count)` of each fingerprint, in emitted order.
fn extents(fingerprints: &[Fingerprint]) -> Vec<(usize, usize, usize)> {
    fingerprints
        .iter()
        .map(|fingerprint| {
            (
                fingerprint.byte_range.start,
                fingerprint.byte_range.end,
                fingerprint.node_count,
            )
        })
        .collect()
}

/// Whether two resolutions name the very same nodes of one tree.
fn same_nodes(left: &[&NormalizedNode], right: &[&NormalizedNode]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(ours, theirs)| std::ptr::eq(*ours, *theirs))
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

#[test]
fn one_pass_yields_the_subtrees_then_the_windows() -> Result<(), String> {
    for (parser, language, source) in fixtures() {
        let tree = parse(parser, source)?;
        for floor in [EVERY_SUBTREE, WINDOW_FLOOR] {
            let plain = collect_tree_fingerprints(&tree, floor, None);
            let subtrees = collect_fingerprints(&tree, floor);
            let windows = collect_sibling_fingerprints(&tree, floor);
            assert!(
                !windows.is_empty(),
                "{language} at {floor}: the fixture has windows"
            );
            assert_eq!(plain.subtrees, subtrees.len(), "{language} at {floor}");
            assert_eq!(
                plain.fingerprints,
                [subtrees, windows].concat(),
                "{language} at {floor}"
            );
            assert_eq!(
                plain.node_digests,
                tree.subtree_node_count(),
                "{language} at {floor}"
            );

            let filtered = collect_tree_fingerprints(&tree, floor, Some(language));
            let subtrees = collect_non_boilerplate_fingerprints(&tree, floor, language);
            let windows = collect_non_boilerplate_sibling_fingerprints(&tree, floor, language);
            assert_eq!(filtered.subtrees, subtrees.len(), "{language} at {floor}");
            assert_eq!(
                filtered.fingerprints,
                [subtrees, windows].concat(),
                "{language} at {floor}"
            );
            assert_eq!(
                filtered.node_digests,
                tree.subtree_node_count(),
                "{language} at {floor}"
            );
        }
    }
    Ok(())
}

#[test]
fn windows_come_narrowest_first_and_left_to_right() {
    let tree = node(
        "block",
        0,
        14,
        vec![
            bush("alpha", 0, 2),
            bush("beta", 2, 3),
            bush("gamma", 5, 4),
            bush("delta", 9, 5),
        ],
    );
    let windows = collect_sibling_fingerprints(&tree, WINDOW_FLOOR);
    assert_eq!(
        extents(&windows),
        [(2, 9, 9), (5, 14, 11), (0, 9, 12), (2, 14, 15), (0, 14, 18)],
        "alpha+beta holds 7 nodes and stays under the floor of {WINDOW_FLOOR}"
    );
    let children: Vec<&NormalizedNode> = tree.children().iter().collect();
    let spans = [(1, 3), (2, 4), (0, 3), (1, 4), (0, 4)];
    for (window, (from, to)) in windows.iter().zip(spans) {
        let members = children.get(from..to).unwrap_or(&[]);
        assert_eq!(members.len(), to - from);
        assert_eq!(
            window.hash,
            window_hash_for_nodes(members, &mut NodeHasher::new(None)),
            "the window over children {from}..{to}"
        );
    }
}

#[test]
fn uniform_runs_loop_headers_and_literal_runs_form_no_window() {
    let uniform = node(
        "block",
        0,
        9,
        vec![bush("same", 0, 3), bush("same", 3, 3), bush("same", 6, 3)],
    );
    assert_eq!(
        extents(&collect_sibling_fingerprints(&uniform, EVERY_SUBTREE)),
        []
    );

    let clauses = || {
        vec![
            bush("init", 0, 2),
            bush("test", 2, 2),
            bush("step", 4, 2),
            bush("body", 6, 2),
        ]
    };
    let header = node("for_statement", 0, 8, clauses());
    assert_eq!(
        extents(&collect_sibling_fingerprints(&header, EVERY_SUBTREE)),
        []
    );
    let block = node("block", 0, 8, clauses());
    assert_eq!(
        extents(&collect_sibling_fingerprints(&block, EVERY_SUBTREE)),
        [
            (0, 4, 6),
            (2, 6, 6),
            (4, 8, 6),
            (0, 6, 9),
            (2, 8, 9),
            (0, 8, 12)
        ],
        "the same four children under a block are six windows"
    );

    let literals = (1..4)
        .map(|at| node(LITERAL_KIND, at, at + 1, Vec::new()))
        .collect();
    let data = node(
        "block",
        0,
        8,
        vec![
            node(LITERAL_KIND, 0, 1, Vec::new()),
            node("list", 1, 4, literals),
            node(LITERAL_KIND, 4, 5, Vec::new()),
            bush("call", 5, 3),
        ],
    );
    assert_eq!(
        extents(&collect_sibling_fingerprints(&data, EVERY_SUBTREE)),
        [(4, 8, 5), (1, 8, 9), (0, 8, 10)],
        "a window of literal data alone is never emitted; one reaching the call is"
    );
}

#[test]
fn a_window_never_holds_an_import_once_the_language_is_known() -> Result<(), String> {
    let tree = parse(&python::PARSER, PYTHON_SOURCE)?;
    let [first_import, second_import, ..] = tree.children() else {
        return Err("the module opens with two imports".to_owned());
    };
    let imports_end = second_import.byte_range.end;
    let plain = collect_sibling_fingerprints(&tree, EVERY_SUBTREE);
    assert!(
        plain
            .iter()
            .any(|window| window.byte_range.start == first_import.byte_range.start),
        "with no language the import run is windowed like any other: {:?}",
        extents(&plain)
    );
    let filtered = collect_non_boilerplate_sibling_fingerprints(&tree, EVERY_SUBTREE, "python");
    assert!(!filtered.is_empty(), "the functions still yield windows");
    assert!(
        filtered
            .iter()
            .all(|window| window.byte_range.start >= imports_end),
        "no window reaches back over an import: {:?}",
        extents(&filtered)
    );
    assert!(
        filtered.len() < plain.len(),
        "the import windows are the ones dropped"
    );
    Ok(())
}

#[test]
fn every_fingerprint_resolves_to_the_same_nodes_with_or_without_the_index() -> Result<(), String> {
    for (parser, language, source) in fixtures() {
        let tree = parse(parser, source)?;
        let index = MerkleIndex::of(&tree);
        let all = collect_tree_fingerprints(&tree, EVERY_SUBTREE, Some(language));
        for (position, fingerprint) in all.fingerprints.iter().enumerate() {
            let plain = resolve_fingerprint_nodes(&tree, fingerprint, None)
                .ok_or_else(|| format!("{language}: fingerprint {position} must resolve"))?;
            let indexed =
                resolve_fingerprint_nodes(&tree, fingerprint, Some(&index)).ok_or_else(|| {
                    format!("{language}: fingerprint {position} must resolve indexed")
                })?;
            assert!(
                same_nodes(&plain, &indexed),
                "{language}: fingerprint {position}"
            );
            let is_window = position >= all.subtrees;
            assert_eq!(
                plain.len() > 1,
                is_window,
                "{language}: fingerprint {position}"
            );
            assert!(
                plain.len() <= MAX_WINDOW_WIDTH,
                "{language}: fingerprint {position}"
            );
            let mass: usize = plain.iter().map(|node| node.subtree_node_count()).sum();
            assert_eq!(
                mass, fingerprint.node_count,
                "{language}: fingerprint {position}"
            );
            let hash = match plain.as_slice() {
                [node] => rehashed(node),
                members => window_hash_for_nodes(members, &mut NodeHasher::new(Some(&index))),
            };
            assert_eq!(hash, fingerprint.hash, "{language}: fingerprint {position}");
        }
    }
    Ok(())
}

/// Levels of the deep fixture: each wraps the one below between two twigs.
const DEEP_LEVELS: usize = 300;
/// Nodes one level adds: itself and two three-node twigs.
const NODES_PER_LEVEL: usize = 7;
/// Windows one level's three children form: two pairs and the triple.
const WINDOWS_PER_LEVEL: usize = 3;
/// Byte offset of the deep fixture's innermost node: room for a twig on
/// each side of it at every level.
const DEEP_CENTRE: usize = DEEP_LEVELS * 2 + 2;

/// A three-node twig of `kind` at `at`.
fn twig(kind: &'static str, at: usize) -> NormalizedNode {
    node(
        kind,
        at,
        at.saturating_add(1),
        vec![
            node("leaf", at, at, Vec::new()),
            node("leaf", at, at, Vec::new()),
        ],
    )
}

/// A tree `DEEP_LEVELS` deep whose every level hosts sibling windows.
fn deep_tree() -> NormalizedNode {
    let core = node(
        "core",
        DEEP_CENTRE,
        DEEP_CENTRE.saturating_add(1),
        Vec::new(),
    );
    (1..=DEEP_LEVELS).fold(core, |inner, level| {
        let reach = level.saturating_mul(2);
        let start = DEEP_CENTRE.saturating_sub(reach);
        let last = DEEP_CENTRE.saturating_add(reach);
        let children = vec![twig("left", start), inner, twig("right", last)];
        node("level", start, last.saturating_add(1), children)
    })
}

#[test]
fn a_tree_is_digested_once_however_deep() {
    let tree = deep_tree();
    let nodes = DEEP_LEVELS * NODES_PER_LEVEL + 1;
    assert_eq!(tree.subtree_node_count(), nodes);
    let all = collect_tree_fingerprints(&tree, WINDOW_FLOOR, None);
    assert_eq!(
        all.node_digests,
        nodes,
        "hashing each level's siblings again would cost about {} digests",
        nodes * DEEP_LEVELS / 2
    );
    let windows = all.fingerprints.len() - all.subtrees;
    assert!(
        windows > (DEEP_LEVELS - 2) * WINDOWS_PER_LEVEL,
        "nearly every level yields its three windows: {windows}"
    );
    assert_eq!(MerkleTable::of(&tree).digests(), nodes);
}

#[test]
fn confirming_a_fingerprint_digests_no_large_subtree() -> Result<(), String> {
    for (parser, language, source) in fixtures() {
        let tree = parse(parser, source)?;
        let index = MerkleIndex::of(&tree);
        let all = collect_tree_fingerprints(&tree, MERKLE_INDEX_MIN_NODES, Some(language));
        let windows = all.fingerprints.len() - all.subtrees;
        assert!(
            all.subtrees > 2 && windows > 0,
            "{language}: subtrees and windows to confirm"
        );
        let mut plain = NodeHasher::new(None);
        let mut indexed = NodeHasher::new(Some(&index));
        for fingerprint in &all.fingerprints {
            let ours = resolve_with(&tree, fingerprint, &mut plain).ok_or("resolves plainly")?;
            let theirs =
                resolve_with(&tree, fingerprint, &mut indexed).ok_or("resolves indexed")?;
            assert!(same_nodes(&ours, &theirs), "{language}");
        }
        let total_mass: usize = all.fingerprints.iter().map(|found| found.node_count).sum();
        assert!(
            plain.digests() >= total_mass,
            "{language}: without an index every confirmation walks its subtree: {} < {total_mass}",
            plain.digests()
        );
        let small_members = windows * MAX_WINDOW_WIDTH * (MERKLE_INDEX_MIN_NODES - 1);
        assert!(
            indexed.digests() <= small_members,
            "{language}: with one, only window members under {MERKLE_INDEX_MIN_NODES} nodes are walked: {} > {small_members}",
            indexed.digests()
        );
        assert!(indexed.digests() * 2 < plain.digests(), "{language}");
    }
    Ok(())
}

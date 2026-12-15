//! [PIPELINE-FINGERPRINT-MERKLE-TABLE] Sibling-window, fingerprint-resolution
//! and work-bound checks backed by [`MerkleTable`] and [`MerkleIndex`].

use super::{
    bush, fixtures, node, parse, rehashed, MerkleIndex, MerkleTable, NodeHasher,
    MERKLE_INDEX_MIN_NODES, PYTHON_SOURCE,
};
use crate::{
    ast::NormalizedNode,
    fingerprint::{collect_fingerprints, collect_non_boilerplate_fingerprints, Fingerprint},
    lang::{python, shared::LITERAL_KIND},
    sibling::{
        collect_non_boilerplate_sibling_fingerprints, collect_sibling_fingerprints,
        collect_tree_fingerprints, window_hash_for_nodes, MAX_WINDOW_WIDTH,
    },
    tokens::{resolve_fingerprint_nodes, resolve_with},
};

/// Every subtree and every window is a candidate.
const EVERY_SUBTREE: usize = 1;
/// A floor that keeps only windows of several statements.
const WINDOW_FLOOR: usize = 8;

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

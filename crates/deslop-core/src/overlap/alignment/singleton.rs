//! Exact constant-time paths for one-node keyroot spans.

use super::{kind_at, small, write, ForestSpan, PostNode};

/// Writes exact distances when either keyroot span is a one-node tree.
///
/// A singleton against an `n`-node tree costs `n - 1` when its kind can be
/// retained anywhere in that tree, otherwise `n` including one relabel. Every
/// leftmost-spine subtree cell is persisted because later keyroot spans splice
/// those cells exactly as they splice general forest-DP results.
pub(super) fn write_distances(span: ForestSpan<'_>, tree_dist: &mut [u32]) -> bool {
    if span.left_leaf == span.left_root {
        return write_left(span, tree_dist);
    }
    if span.right_leaf == span.right_root {
        return write_right(span, tree_dist);
    }
    false
}

/// Writes a singleton-left span against every right leftmost-spine subtree.
fn write_left(span: ForestSpan<'_>, tree_dist: &mut [u32]) -> bool {
    write_singleton(
        Side::left(span),
        Side::right(span),
        span,
        left_slot,
        tree_dist,
    )
}

/// Writes every left leftmost-spine subtree against a singleton right span.
fn write_right(span: ForestSpan<'_>, tree_dist: &mut [u32]) -> bool {
    write_singleton(
        Side::right(span),
        Side::left(span),
        span,
        right_slot,
        tree_dist,
    )
}

/// One side of a keyroot span: its post-order nodes, leaf and root.
#[derive(Clone, Copy)]
struct Side<'seq> {
    /// The sequence the keyroot indexes into.
    nodes: &'seq [PostNode],
    /// Leftmost leaf of the keyroot (1-based).
    leaf: usize,
    /// The keyroot (1-based).
    root: usize,
}

impl<'seq> Side<'seq> {
    /// The span's left keyroot.
    fn left(span: ForestSpan<'seq>) -> Self {
        Self {
            nodes: span.left,
            leaf: span.left_leaf,
            root: span.left_root,
        }
    }

    /// The span's right keyroot.
    fn right(span: ForestSpan<'seq>) -> Self {
        Self {
            nodes: span.right,
            leaf: span.right_leaf,
            root: span.right_root,
        }
    }

    /// The kind at the keyroot; empty when the index is out of range.
    fn root_kind(self) -> &'static str {
        kind_at(self.nodes, self.root)
    }

    /// Post-order nodes covered by the keyroot span.
    fn subtree(self) -> Option<&'seq [PostNode]> {
        self.nodes.get(self.leaf.saturating_sub(1)..self.root)
    }
}

/// Writes the one-node `singleton` against every leftmost-spine subtree
/// of `tree`, each cell at the slot `slot` names.
fn write_singleton(
    singleton: Side<'_>,
    tree: Side<'_>,
    span: ForestSpan<'_>,
    slot: fn(ForestSpan<'_>, usize) -> usize,
    tree_dist: &mut [u32],
) -> bool {
    let Some(tree_nodes) = tree.subtree() else {
        return false;
    };
    write_against_tree(singleton.root_kind(), tree_nodes, tree_dist, |position| {
        slot(span, position)
    });
    true
}

/// Tree-distance slot for a singleton-left subtree pair.
fn left_slot(span: ForestSpan<'_>, position: usize) -> usize {
    span.left_root
        .saturating_mul(span.tree_stride)
        .saturating_add(span.right_leaf)
        .saturating_add(position)
}

/// Tree-distance slot for a singleton-right subtree pair.
fn right_slot(span: ForestSpan<'_>, position: usize) -> usize {
    span.left_leaf
        .saturating_add(position)
        .saturating_mul(span.tree_stride)
        .saturating_add(span.right_root)
}

/// Writes singleton-to-tree distance cells along the tree's leftmost spine.
fn write_against_tree(
    singleton_kind: &'static str,
    tree: &[PostNode],
    tree_dist: &mut [u32],
    slot: impl Fn(usize) -> usize,
) {
    let Some(leftmost) = tree.first().map(|node| node.leftmost) else {
        return;
    };
    let mut matched = false;
    for (position, node) in tree.iter().enumerate() {
        matched |= node.kind == singleton_kind;
        if node.leftmost == leftmost {
            let distance = position.saturating_add(usize::from(!matched));
            write(tree_dist, slot(position), small(distance));
        }
    }
}

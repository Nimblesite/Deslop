//! Merkle hashes kept beside a tree ([PIPELINE-FINGERPRINT-MERKLE-TABLE]).
//!
//! A subtree's hash is a pure function of the tree, and every stage after
//! fingerprinting asks for it again: the sibling pass once per child at
//! every level, and each fingerprint resolution once per member it
//! confirms. Re-deriving it walks the whole subtree, so a deep tree paid
//! for its nodes once per ancestor, and a resolved endpoint once per stage
//! that read it — around a fifth of a corpus-scale scan's CPU. The two
//! structures here hold what one bottom-up pass already computed:
//!
//! - [`MerkleTable`]: every node's hash, in pre-order. Transient: the
//!   sibling pass builds it for one file and drops it.
//! - [`MerkleIndex`]: the hashes of the larger subtrees only, keyed by
//!   span and mass. Small enough to stay beside a parsed tree for a whole
//!   render, so resolving a fingerprint costs its descent, not its mass.
//!
//! Neither changes a digest: both are filled by [`super::hash_and_collect`],
//! the one definition of the hash.

use super::{hash_and_collect, subtree_hash, Fingerprint, HashScratch};
use crate::ast::NormalizedNode;

/// Smallest subtree the index keeps. Below this a subtree is cheaper to
/// re-hash than to store: the index stays a few percent of its tree while
/// a lookup miss costs at most this many node digests.
pub(crate) const MERKLE_INDEX_MIN_NODES: usize = 16;

/// Every node's Merkle hash, in pre-order
/// ([PIPELINE-FINGERPRINT-MERKLE-TABLE]).
#[derive(Debug)]
pub(crate) struct MerkleTable {
    /// One hash per node; position `0` is the root.
    hashes: Vec<[u8; 32]>,
    /// Node digests the build computed: one per node.
    digests: usize,
}

impl MerkleTable {
    /// Hashes every node under `root` in one bottom-up pass.
    pub(crate) fn of(root: &NormalizedNode) -> Self {
        Self::build(root, usize::MAX, None, true, &mut |_, _| {})
    }

    /// Hashes every node under `root` in the same pass that visits the
    /// fingerprints [`super::collect_non_boilerplate_fingerprints`] (or,
    /// with no `language`, [`super::collect_fingerprints`]) would return,
    /// so a caller wanting both pays for one walk.
    pub(crate) fn collecting(
        root: &NormalizedNode,
        min_nodes: usize,
        language: Option<&str>,
        visit: &mut impl FnMut(&NormalizedNode, Fingerprint),
    ) -> Self {
        Self::build(root, min_nodes, language, false, visit)
    }

    /// One recording walk of [`hash_and_collect`].
    fn build(
        root: &NormalizedNode,
        min_nodes: usize,
        language: Option<&str>,
        inside_boilerplate: bool,
        visit: &mut impl FnMut(&NormalizedNode, Fingerprint),
    ) -> Self {
        let mut scratch = HashScratch {
            table: vec![[0_u8; 32]; root.subtree_node_count()],
            ..HashScratch::default()
        };
        let _root = hash_and_collect(
            root,
            min_nodes,
            visit,
            language,
            inside_boilerplate,
            &mut scratch,
        );
        Self {
            digests: scratch.digests(),
            hashes: scratch.table,
        }
    }

    /// Node digests the build computed.
    pub(crate) fn digests(&self) -> usize {
        self.digests
    }

    /// The hash of the node at pre-order position `preorder`.
    pub(crate) fn hash(&self, preorder: usize) -> Option<[u8; 32]> {
        self.hashes.get(preorder).copied()
    }

    /// The hash of `node`, which sits at pre-order position `preorder` of
    /// the tree this table was built from; re-derived when the position
    /// lies outside the table.
    pub(crate) fn hash_at<'tree>(
        &self,
        preorder: usize,
        node: &'tree NormalizedNode,
        scratch: &mut HashScratch<'tree>,
    ) -> [u8; 32] {
        self.hash(preorder)
            .unwrap_or_else(|| subtree_hash(node, scratch))
    }
}

/// What names one subtree inside its tree: its span and its mass. A node
/// and a descendant covering the same bytes differ in mass, so only
/// zero-width twins can share a key ([`MerkleIndex::of`] drops those).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct IndexKey {
    /// Inclusive start offset in bytes.
    start: u32,
    /// Exclusive end offset in bytes.
    end: u32,
    /// Nodes in the subtree.
    nodes: u32,
}

impl IndexKey {
    /// The key of `node`, or `None` when an offset does not fit the
    /// index's 32-bit fields; such a node is simply never indexed.
    fn of(node: &NormalizedNode) -> Option<Self> {
        Some(Self {
            start: u32::try_from(node.byte_range.start).ok()?,
            end: u32::try_from(node.byte_range.end).ok()?,
            nodes: u32::try_from(node.subtree_node_count()).ok()?,
        })
    }
}

/// One indexed subtree.
#[derive(Debug, Clone, Copy)]
struct IndexEntry {
    /// The subtree's span and mass.
    key: IndexKey,
    /// Its Merkle hash.
    hash: [u8; 32],
}

/// The Merkle hashes of one tree's larger subtrees, looked up by span and
/// mass ([PIPELINE-FINGERPRINT-MERKLE-TABLE]). Answers exactly what
/// [`subtree_hash`] would, or nothing.
#[derive(Debug, Default)]
pub struct MerkleIndex {
    /// Sorted by key; keys are unique.
    entries: Vec<IndexEntry>,
}

impl MerkleIndex {
    /// Indexes every subtree of `root` holding at least
    /// [`MERKLE_INDEX_MIN_NODES`] nodes.
    #[must_use]
    pub fn of(root: &NormalizedNode) -> Self {
        let table = MerkleTable::of(root);
        let mut entries = Vec::new();
        let mut pending = vec![(root, 0_usize)];
        while let Some((node, preorder)) = pending.pop() {
            if let (Some(key), Some(hash)) = (IndexKey::of(node), table.hash(preorder)) {
                entries.push(IndexEntry { key, hash });
            }
            push_indexed_children(node, preorder, &mut pending);
        }
        entries.sort_unstable_by_key(|entry| entry.key);
        drop_ambiguous(&mut entries);
        entries.shrink_to_fit();
        Self { entries }
    }

    /// The hash of `node`, when the index holds it. `node` must belong to
    /// the tree this index was built from.
    pub(crate) fn hash_of(&self, node: &NormalizedNode) -> Option<[u8; 32]> {
        if node.subtree_node_count() < MERKLE_INDEX_MIN_NODES {
            return None;
        }
        let key = IndexKey::of(node)?;
        let position = self
            .entries
            .binary_search_by_key(&key, |entry| entry.key)
            .ok()?;
        self.entries.get(position).map(|entry| entry.hash)
    }

    /// Subtrees the index holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index holds no subtree.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Queues each child of `node` large enough to index, with its pre-order
/// position: one past its parent's, then past each earlier sibling's
/// whole subtree.
fn push_indexed_children<'tree>(
    node: &'tree NormalizedNode,
    preorder: usize,
    pending: &mut Vec<(&'tree NormalizedNode, usize)>,
) {
    let mut position = preorder.saturating_add(1);
    for child in node.children() {
        let mass = child.subtree_node_count();
        if mass >= MERKLE_INDEX_MIN_NODES {
            pending.push((child, position));
        }
        position = position.saturating_add(mass);
    }
}

/// Leaves one entry per key, and none for a key two different subtrees
/// share: zero-width siblings of equal mass can, and a lookup must never
/// answer for the wrong one.
fn drop_ambiguous(entries: &mut Vec<IndexEntry>) {
    let mut conflicted: Vec<IndexKey> = entries
        .windows(2)
        .filter_map(|pair| match pair {
            [first, second] if first.key == second.key && first.hash != second.hash => {
                Some(first.key)
            }
            _ => None,
        })
        .collect();
    conflicted.dedup();
    entries.dedup_by_key(|entry| entry.key);
    entries.retain(|entry| conflicted.binary_search(&entry.key).is_err());
}

/// Answers nodes' Merkle hashes for one piece of work: from their tree's
/// [`MerkleIndex`] when its source keeps one, by re-hashing the subtree
/// otherwise. Either way the value [`subtree_hash`] returns.
#[derive(Default)]
pub(crate) struct NodeHasher<'index, 'tree> {
    /// The index of the tree every asked node belongs to, when kept.
    index: Option<&'index MerkleIndex>,
    /// Buffers a re-hash borrows, reused from node to node.
    scratch: HashScratch<'tree>,
}

impl<'index, 'tree> NodeHasher<'index, 'tree> {
    /// A hasher for nodes of the tree `index` was built from; with no
    /// index, every hash is re-derived.
    pub(crate) fn new(index: Option<&'index MerkleIndex>) -> Self {
        Self {
            index,
            scratch: HashScratch::default(),
        }
    }

    /// The Merkle hash of `node`.
    pub(crate) fn hash(&mut self, node: &'tree NormalizedNode) -> [u8; 32] {
        self.index
            .and_then(|index| index.hash_of(node))
            .unwrap_or_else(|| subtree_hash(node, &mut self.scratch))
    }

    /// Node digests computed so far because the index held no answer.
    #[cfg(test)]
    pub(crate) fn digests(&self) -> usize {
        self.scratch.digests()
    }
}

#[cfg(test)]
mod tests;

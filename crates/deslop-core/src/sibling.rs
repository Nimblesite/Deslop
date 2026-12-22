//! Sibling-sequence fingerprinting ([DECISION-TYPE3-TWO-PASS], step 1).
//!
//! Chilowicz et al. 2009 ([TECH-AST-FINGERPRINT]) extend exact subtree
//! clones to near-miss clones by treating **contiguous sibling sequences**
//! under a shared parent as first-class fingerprint inputs. This module
//! emits one [`Fingerprint`] per contiguous sibling window whose combined
//! node count is ≥ `min_nodes`. The existing hash-bucket clusterer then
//! groups matching sibling windows the same way it groups matching
//! subtrees — no new clustering code required.
//!
//! Byte ranges on sibling fingerprints span from the first sibling's start
//! to the last sibling's end, so the renderer still produces exact byte
//! ranges for Type-3 candidates discovered this way.

use blake3::Hasher;

use crate::{
    ast::{ByteRange, NormalizedNode},
    boilerplate::{is_boilerplate, is_import_boilerplate_only_subtree},
    fingerprint::{
        is_literal_data_item, is_literal_data_subtree, Fingerprint, HashScratch, MerkleTable,
        NodeHasher,
    },
};

/// Synthetic node kind used as the hash prefix for a sibling window. The
/// prefix is length-aware so a window of 3 siblings does not collide with
/// a window of 4, even if the first 3 children are identical.
const SIBLING_WINDOW_KIND: &str = "__sibling_window__";

/// Maximum sibling-window width. Caps quadratic growth at parents with many
/// children — the typical Type-3 near-miss clone spans a handful of
/// statements, not an entire class body. Values above 8 in practice only
/// rediscover matches the exact subtree pass already emitted.
pub const MAX_WINDOW_WIDTH: usize = 8;

/// Emits a [`Fingerprint`] for every contiguous sibling window whose total
/// subtree node count meets `min_nodes`. Singleton windows are skipped —
/// those are already covered by [`collect_fingerprints`] on the subtree
/// itself. The root node contributes its own children windows recursively.
///
/// [`collect_fingerprints`]: crate::fingerprint::collect_fingerprints
#[must_use]
#[cfg(any(test, feature = "test-support"))]
pub fn collect_sibling_fingerprints(root: &NormalizedNode, min_nodes: usize) -> Vec<Fingerprint> {
    let mut out = Vec::new();
    let _rederived = collect_windows(root, &MerkleTable::of(root), min_nodes, None, &mut out);
    out
}

/// Emits sibling-window fingerprints excluding import/prologue boilerplate.
#[must_use]
#[cfg(any(test, feature = "test-support"))]
pub fn collect_non_boilerplate_sibling_fingerprints(
    root: &NormalizedNode,
    min_nodes: usize,
    language: &str,
) -> Vec<Fingerprint> {
    let mut out = Vec::new();
    let table = MerkleTable::of(root);
    let _rederived = collect_windows(root, &table, min_nodes, Some(language), &mut out);
    out
}

/// Every fingerprint of one tree — its subtrees, then its sibling windows.
#[derive(Debug, Default)]
pub struct TreeFingerprints {
    /// Subtree fingerprints first, sibling windows after them.
    pub fingerprints: Vec<Fingerprint>,
    /// How many leading entries are whole subtrees.
    pub subtrees: usize,
    /// Node digests the pass computed: one per node of the tree, however
    /// deep it is ([PIPELINE-FINGERPRINT-MERKLE-TABLE]).
    pub node_digests: usize,
}

/// Fingerprints `root` for the corpus: every subtree, then every sibling
/// window, from **one** hashing pass ([PIPELINE-FINGERPRINT-MERKLE-TABLE]).
/// The list is exactly [`collect_fingerprints`] followed by
/// [`collect_sibling_fingerprints`] (or their boilerplate-filtering forms
/// when `language` is given), in that order.
///
/// [`collect_fingerprints`]: crate::fingerprint::collect_fingerprints
#[must_use]
pub fn collect_tree_fingerprints(
    root: &NormalizedNode,
    min_nodes: usize,
    language: Option<&str>,
) -> TreeFingerprints {
    let mut fingerprints = Vec::new();
    let table = MerkleTable::collecting(root, min_nodes, language, &mut |_, fingerprint| {
        fingerprints.push(fingerprint);
    });
    let subtrees = fingerprints.len();
    let rederived = collect_windows(root, &table, min_nodes, language, &mut fingerprints);
    TreeFingerprints {
        fingerprints,
        subtrees,
        node_digests: table.digests().saturating_add(rederived),
    }
}

/// One node whose children may form windows.
struct Host<'tree> {
    /// The parent of the candidate windows.
    node: &'tree NormalizedNode,
    /// The node's pre-order position: its key into the [`MerkleTable`].
    preorder: usize,
    /// Whether an ancestor is boilerplate.
    inside_boilerplate: bool,
}

/// Visits every node of `root` in pre-order, emitting the sibling windows
/// among its children whose aggregated node count clears `min_nodes`.
/// Child hashes come from `table`, built once for the whole tree, so the
/// walk hashes nothing but the windows themselves; it keeps an explicit
/// stack, so a tree at the depth limit costs heap, not thread stack.
/// Returns the node digests it still had to compute: none, when `table`
/// was built from `root`.
fn collect_windows(
    root: &NormalizedNode,
    table: &MerkleTable,
    min_nodes: usize,
    language: Option<&str>,
    out: &mut Vec<Fingerprint>,
) -> usize {
    let mut run = SiblingRun::default();
    let mut pending = vec![Host {
        node: root,
        preorder: 0,
        inside_boilerplate: false,
    }];
    while let Some(host) = pending.pop() {
        let boilerplate = host.inside_boilerplate
            || is_boilerplate(language, host.node)
            || is_literal_data_subtree(host.node);
        if !boilerplate && hosts_sibling_windows(host.node) {
            run.emit_windows(&host, table, min_nodes, language, out);
        }
        push_children(&host, boilerplate, &mut pending);
    }
    run.scratch.digests()
}

/// Queues `host`'s children so the leftmost is visited next, each at its
/// pre-order position: a subtree occupies the positions from its root's to
/// that plus its mass, so the last child ends where its parent does.
fn push_children<'tree>(host: &Host<'tree>, boilerplate: bool, pending: &mut Vec<Host<'tree>>) {
    let mut position = host.preorder.saturating_add(host.node.subtree_node_count());
    for child in host.node.children().iter().rev() {
        position = position.saturating_sub(child.subtree_node_count());
        pending.push(Host {
            node: child,
            preorder: position,
            inside_boilerplate: boilerplate,
        });
    }
}

/// The C-family `for` whose initialiser, condition and update sit as
/// direct children beside the body (C, C#, JavaScript, TypeScript, Dart,
/// PHP). Go wraps the three in one `for_clause`, so it never reaches here.
const FLAT_HEADER_FOR_STATEMENT: &str = "for_statement";

/// [PIPELINE-FINGERPRINT-SIBLING-HOST] A window is a run of statements or
/// declarations. The children of a flat-header `for` are three clauses of
/// one statement plus its body: a window over them is either the loop
/// header alone — `for (int i = 0; i < n; i++)` is an idiom, not a copy —
/// or header-plus-body, which the `for_statement` subtree already
/// fingerprints. Neither adds evidence, so no window forms there.
fn hosts_sibling_windows(node: &NormalizedNode) -> bool {
    node.kind != FLAT_HEADER_FOR_STATEMENT
}

/// Returns `true` when every element of `hashes` is identical.
///
/// A uniform sibling sequence means every same-width window is trivially
/// hash-equivalent — none of those windows represent real duplicates since
/// the clusterer would see thousands of identical fingerprints. Individual
/// subtree fingerprinting already covers the case where multiple identical
/// subtrees exist side-by-side.
fn all_hashes_uniform(hashes: &[[u8; 32]]) -> bool {
    match hashes.first() {
        None => true,
        Some(first) => hashes.iter().all(|h| h == first),
    }
}

/// Smallest sibling window: a lone sibling is its own subtree fingerprint.
const MIN_WINDOW_WIDTH: usize = 2;

/// Totals over the siblings before one position of a run, so any window's
/// mass and make-up are two subtractions rather than a pass over it.
#[derive(Clone, Copy, Default)]
struct Before {
    /// Nodes in those siblings' subtrees.
    nodes: usize,
    /// How many of them are import/prologue boilerplate.
    imports: usize,
    /// How many of them are literal data.
    literals: usize,
}

/// One host's children, measured once: every window over them reads these
/// buffers, which are reused from host to host.
#[derive(Default)]
struct SiblingRun<'tree> {
    /// Each sibling's Merkle hash.
    hashes: Vec<[u8; 32]>,
    /// Totals before each sibling, then the totals of the whole run.
    before: Vec<Before>,
    /// Buffers for re-deriving a hash the table does not hold.
    scratch: HashScratch<'tree>,
}

impl<'tree> SiblingRun<'tree> {
    /// Pushes one fingerprint per contiguous window of `host`'s children
    /// that clears `min_nodes`, narrowest windows first, each width left to
    /// right.
    ///
    /// [PIPELINE-FINGERPRINT-MERKLE] BUG #61: literal-only containers
    /// (dicts, lists) are boilerplate to [`collect_windows`], so their
    /// entries never reach here; and when every sibling hashes identically
    /// after normalisation (a C# repetitive pattern), every same-width
    /// window is trivially equal — not a real clone, and already covered by
    /// the subtree fingerprints — so none is emitted.
    fn emit_windows(
        &mut self,
        host: &Host<'tree>,
        table: &MerkleTable,
        min_nodes: usize,
        language: Option<&str>,
        out: &mut Vec<Fingerprint>,
    ) {
        let siblings = host.node.children();
        let mass = host.node.subtree_node_count().saturating_sub(1);
        if siblings.len() < MIN_WINDOW_WIDTH || mass < min_nodes {
            return;
        }
        self.measure(siblings, host.preorder.saturating_add(1), table, language);
        if all_hashes_uniform(&self.hashes) {
            return;
        }
        for width in MIN_WINDOW_WIDTH..=MAX_WINDOW_WIDTH.min(siblings.len()) {
            for start in 0..=siblings.len().saturating_sub(width) {
                self.emit_window(siblings, start, width, min_nodes, out);
            }
        }
    }

    /// Reads each sibling's hash from `table` and accumulates the running
    /// totals; the first sibling sits at pre-order position `first`.
    fn measure(
        &mut self,
        siblings: &'tree [NormalizedNode],
        first: usize,
        table: &MerkleTable,
        language: Option<&str>,
    ) {
        self.hashes.clear();
        self.before.clear();
        let mut before = Before::default();
        for sibling in siblings {
            let position = first.saturating_add(before.nodes);
            let hash = table.hash_at(position, sibling, &mut self.scratch);
            self.hashes.push(hash);
            self.before.push(before);
            before.nodes = before.nodes.saturating_add(sibling.subtree_node_count());
            before.imports = before
                .imports
                .saturating_add(usize::from(is_import_only(language, sibling)));
            before.literals = before
                .literals
                .saturating_add(usize::from(is_literal_data_item(sibling)));
        }
        self.before.push(before);
    }

    /// Emits the window of `width` siblings from `start`, unless it holds
    /// import/prologue boilerplate, is literal data throughout, or is too
    /// light.
    fn emit_window(
        &self,
        siblings: &[NormalizedNode],
        start: usize,
        width: usize,
        min_nodes: usize,
        out: &mut Vec<Fingerprint>,
    ) {
        let end = start.saturating_add(width);
        let (Some(from), Some(to)) = (self.before.get(start), self.before.get(end)) else {
            return;
        };
        let node_count = to.nodes.saturating_sub(from.nodes);
        let holds_import = to.imports > from.imports;
        let all_literal = to.literals.saturating_sub(from.literals) == width;
        if holds_import || all_literal || node_count < min_nodes {
            return;
        }
        if let (Some(first), Some(last)) =
            (siblings.get(start), siblings.get(end.saturating_sub(1)))
        {
            let hash = hash_window(&self.hashes, start, end);
            out.push(window_fingerprint(first, last, hash, node_count));
        }
    }
}

/// Whether `node` is import/prologue boilerplate for `language`, which
/// keeps every window holding it out of the report.
fn is_import_only(language: Option<&str>, node: &NormalizedNode) -> bool {
    language.is_some_and(|lang| is_import_boilerplate_only_subtree(lang, node))
}

/// Materialises one sibling-window fingerprint covering
/// `(first, last)`. Callers pass the endpoints explicitly — both come
/// from `slice::first` / `slice::last` on a `slice::windows(w)` slice
/// where `w >= 2`, so they are always `Some` by construction and the
/// `Option` is unwrapped at the call site.
fn window_fingerprint(
    first: &NormalizedNode,
    last: &NormalizedNode,
    hash: [u8; 32],
    node_count: usize,
) -> Fingerprint {
    Fingerprint {
        hash,
        file_id: first.file_id,
        byte_range: ByteRange {
            start: first.byte_range.start,
            end: last.byte_range.end,
        },
        node_count,
    }
}

/// Hashes the children in `child_hashes[start..end]` prefixed by
/// [`SIBLING_WINDOW_KIND`] and the window length, so windows of different
/// widths never collide.
fn hash_window(child_hashes: &[[u8; 32]], start: usize, end: usize) -> [u8; 32] {
    let mut hasher = Hasher::new();
    let _ = hasher.update(SIBLING_WINDOW_KIND.as_bytes());
    let _ = hasher.update(b"\0");
    let width = u32::try_from(end.saturating_sub(start)).unwrap_or(u32::MAX);
    let _ = hasher.update(&width.to_le_bytes());
    for index in start..end {
        let child_hash = child_hashes.get(index).copied().unwrap_or([0_u8; 32]);
        let _ = hasher.update(&child_hash);
    }
    hasher.finalize().into()
}

/// Confirms that resolved children are the emitted synthetic window, not a
/// same-range grammar wrapper ([FUSED-SHARED-SUBTREE-BOUND]).
pub(crate) fn window_matches_hash<'tree>(
    nodes: &[&'tree NormalizedNode],
    hash: [u8; 32],
    hasher: &mut NodeHasher<'_, 'tree>,
) -> bool {
    window_hash_for_nodes(nodes, hasher) == hash
}

/// Synthetic hash of an already-resolved sibling run. `hasher` answers
/// each member's hash from its tree's Merkle index when one is kept, and
/// re-derives it otherwise ([PIPELINE-FINGERPRINT-MERKLE-TABLE]).
pub(crate) fn window_hash_for_nodes<'tree>(
    nodes: &[&'tree NormalizedNode],
    hasher: &mut NodeHasher<'_, 'tree>,
) -> [u8; 32] {
    let child_hashes: Vec<_> = nodes.iter().map(|node| hasher.hash(node)).collect();
    hash_window(&child_hashes, 0, child_hashes.len())
}

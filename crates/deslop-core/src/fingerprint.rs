//! Merkle subtree fingerprinting.
//!
//! Implements [PIPELINE-FINGERPRINT-MERKLE]: bottom-up `blake3` hash over
//! `NormalizedNode`. Each entry retains byte range, file id, subtree node
//! count, and hash so downstream clustering can group by hash and the
//! renderer can cite exact source locations.

use blake3::Hasher;

use crate::{
    ast::{ByteRange, NormalizedNode},
    boilerplate::{is_boilerplate, is_whole_file_scaffolding},
    lang::shared::{FILE_KIND, LITERAL_KIND},
    state::FileId,
};

/// Merkle hashes kept beside a tree ([PIPELINE-FINGERPRINT-MERKLE-TABLE]).
mod merkle;
pub use merkle::MerkleIndex;
pub(crate) use merkle::{MerkleTable, NodeHasher};

/// A hashed subtree ready for clustering.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    /// `blake3` digest of the normalised subtree.
    pub hash: [u8; 32],
    /// File this subtree lives in.
    pub file_id: FileId,
    /// Byte range spanned in the source file.
    pub byte_range: ByteRange,
    /// Total number of nodes in the subtree, including the root.
    pub node_count: usize,
}

impl Fingerprint {
    /// A `node_count`-node occurrence of `hash` over `len` bytes from `start`.
    #[cfg(test)]
    pub(crate) fn at(
        hash: [u8; 32],
        file_id: FileId,
        (start, len): (usize, usize),
        node_count: usize,
    ) -> Self {
        Self {
            hash,
            file_id,
            byte_range: ByteRange {
                start,
                end: start.saturating_add(len),
            },
            node_count,
        }
    }

    /// Whether `inner` lies wholly inside this occurrence, in the same file.
    #[must_use]
    pub fn covers(&self, inner: &Self) -> bool {
        self.file_id == inner.file_id && self.byte_range.covers(inner.byte_range)
    }

    /// Whether `other` shares at least one byte with this occurrence, in
    /// the same file.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.file_id == other.file_id && self.byte_range.overlaps(other.byte_range)
    }
}

/// Both endpoints of the pair indexing `fingerprints` at `left` and
/// `right`, or `None` when either index falls outside it.
#[must_use]
pub(crate) fn endpoint_pair(
    fingerprints: &[Fingerprint],
    left: usize,
    right: usize,
) -> Option<(&Fingerprint, &Fingerprint)> {
    Some((fingerprints.get(left)?, fingerprints.get(right)?))
}

/// Returns fingerprints for every subtree in `root` whose size is
/// `>= min_nodes`. The root itself is included when it meets the threshold
/// and is not denied a view by [`is_viewless_root`]; with no language, only
/// the only-child rule can deny it.
#[must_use]
pub fn collect_fingerprints(root: &NormalizedNode, min_nodes: usize) -> Vec<Fingerprint> {
    let mut out = Vec::new();
    visit_fingerprints(root, min_nodes, |_, fingerprint| out.push(fingerprint));
    out
}

/// Visits each emitted fingerprint beside the exact node it describes.
/// Byte ranges can be shared by a grammar wrapper and its child, so
/// [FUSED-SHARED-SUBTREE-CORE] must retain node identity during indexing.
pub(crate) fn visit_fingerprints(
    root: &NormalizedNode,
    min_nodes: usize,
    mut visit: impl FnMut(&NormalizedNode, Fingerprint),
) {
    let _ = hash_and_collect(
        root,
        min_nodes,
        &mut visit,
        None,
        false,
        &mut HashScratch::default(),
    );
}

/// Returns fingerprints for non-boilerplate subtrees only.
#[must_use]
#[cfg(any(test, feature = "test-support"))]
pub fn collect_non_boilerplate_fingerprints(
    root: &NormalizedNode,
    min_nodes: usize,
    language: &str,
) -> Vec<Fingerprint> {
    let mut out = Vec::new();
    let _ = hash_and_collect(
        root,
        min_nodes,
        &mut |_, fingerprint| out.push(fingerprint),
        Some(language),
        false,
        &mut HashScratch::default(),
    );
    out
}

/// Hashes `node` bottom-up, visiting a [`Fingerprint`] whenever a
/// subtree meets the minimum node count. Returns `(hash, subtree_node_count)`
/// for the caller to incorporate into its own hash.
///
/// `scratch` supplies the frame stack and hash arena; a caller invoking this
/// repeatedly over one tree ([`subtree_hash`]) reuses their capacity so the
/// walk allocates only on its first call.
/// The root hash is returned by value; its arena entry is then removed
/// to restore the caller's scratch baseline.
fn hash_and_collect<'tree>(
    node: &'tree NormalizedNode,
    min_nodes: usize,
    visit: &mut impl FnMut(&NormalizedNode, Fingerprint),
    language: Option<&str>,
    inside_boilerplate: bool,
    scratch: &mut HashScratch<'tree>,
) -> ([u8; 32], usize) {
    let mut root_result = ([0_u8; 32], 0_usize);
    scratch.visited = 0;
    scratch.descend(node, language, inside_boilerplate);
    while let Some(step) = next_step(&mut scratch.frames) {
        match step {
            Step::Descend(child, inherited) => scratch.descend(child, language, inherited),
            Step::Finish => finish_top(scratch, min_nodes, visit, &mut root_result),
        }
    }
    let _root_hash = scratch.hashes.pop();
    root_result
}

/// Pops the finished top frame, folding its result into its parent — or into
/// `root_result` when the stack empties.
fn finish_top(
    scratch: &mut HashScratch<'_>,
    min_nodes: usize,
    visit: &mut impl FnMut(&NormalizedNode, Fingerprint),
    root_result: &mut ([u8; 32], usize),
) {
    let Some(frame) = scratch.frames.pop() else {
        return;
    };
    let preorder = frame.preorder;
    let (hash, count) = frame.finish(min_nodes, visit, &mut scratch.hashes);
    scratch.digests = scratch.digests.saturating_add(1);
    if let Some(slot) = scratch.table.get_mut(preorder) {
        *slot = hash;
    }
    match scratch.frames.last_mut() {
        Some(parent) => parent.absorb(count),
        None => *root_result = (hash, count),
    }
}

/// Reusable buffers for [`hash_and_collect`]: the explicit frame stack and
/// the arena of finished child hashes.
///
/// [`subtree_hash`] runs once per sibling at every node of the sibling walk,
/// so a fresh allocation per call is a measured ~10% scan regression; the
/// walk instead borrows these buffers, which grow once and are then reused
/// allocation-free.
#[derive(Default)]
pub(crate) struct HashScratch<'tree> {
    /// In-progress frames, one per node on the current root-to-node path.
    frames: Vec<Frame<'tree>>,
    /// Finished child hashes; each open frame's children occupy the
    /// contiguous run starting at its [`Frame::hash_base`].
    hashes: Vec<[u8; 32]>,
    /// Every finished node's hash by pre-order position, when a caller
    /// sized it to keep them ([`MerkleTable`]); empty otherwise, and then
    /// nothing is recorded.
    table: Vec<[u8; 32]>,
    /// Nodes opened so far in the current walk: the next pre-order position.
    visited: usize,
    /// Node digests computed through these buffers, over every walk: the
    /// work figure the hashing gates assert on
    /// ([PIPELINE-FINGERPRINT-MERKLE-TABLE]).
    digests: usize,
}

impl<'tree> HashScratch<'tree> {
    /// Node digests computed through these buffers so far.
    pub(crate) fn digests(&self) -> usize {
        self.digests
    }

    /// Opens a node at the current end of the shared child-hash arena.
    fn descend(&mut self, node: &'tree NormalizedNode, language: Option<&str>, inherited: bool) {
        let preorder = self.visited;
        self.visited = self.visited.saturating_add(1);
        self.frames.push(Frame::new(
            node,
            language,
            inherited,
            self.hashes.len(),
            preorder,
        ));
    }
}

/// One node's in-progress state on [`hash_and_collect`]'s explicit stack.
///
/// The walk is iterative rather than recursive so a file the
/// [`MAX_AST_DEPTH`] guard *accepts* cannot exhaust a 1 MB thread stack
/// (Windows' default) part-way down and abort the process with no report at
/// all — every duplicate in every other file lost. Pinned by
/// `deslop::fsharp_deep_match_stack_overflow`.
///
/// The frame is deliberately small. A `blake3::Hasher` is ~1.9 KB, and
/// holding one per open node made deep walks pay for hasher-sized memcpys on
/// every stack growth; instead children's hashes accumulate in
/// [`HashScratch::hashes`] and the hasher exists only inside
/// [`Frame::finish`], fed `kind`, the separator, then the child hashes in
/// order — byte-for-byte the digest input of the original recursive walk.
///
/// [`MAX_AST_DEPTH`]: crate::lang::shared::MAX_AST_DEPTH
struct Frame<'tree> {
    /// The node being hashed.
    node: &'tree NormalizedNode,
    /// Start of this node's finished child hashes in
    /// [`HashScratch::hashes`].
    hash_base: usize,
    /// This node's pre-order position in the walk.
    preorder: usize,
    /// Index of the next child to descend into.
    next_child: usize,
    /// Nodes counted in this subtree so far, including the node itself.
    node_count: usize,
    /// Whether this node or an ancestor is boilerplate.
    boilerplate: bool,
    /// A node denied its own view while its hash still contributes to its parent.
    viewless: bool,
}

/// What the walk does next with the frame on top of the stack.
enum Step<'tree> {
    /// Descend into this child, which inherits the boilerplate flag.
    Descend(&'tree NormalizedNode, bool),
    /// The top frame has no children left; the caller pops it.
    Finish,
}

impl<'tree> Frame<'tree> {
    /// Opens a frame over `node` whose children's hashes will land at
    /// `hash_base` on the shared arena.
    fn new(
        node: &'tree NormalizedNode,
        language: Option<&str>,
        inherited: bool,
        hash_base: usize,
        preorder: usize,
    ) -> Self {
        Self {
            node,
            hash_base,
            preorder,
            next_child: 0,
            node_count: 1,
            boilerplate: inherited
                || is_boilerplate(language, node)
                || is_literal_data_subtree(node),
            viewless: is_viewless_root(language, node) || is_type_reference(language, node),
        }
    }

    /// Folds a finished child's node count into this frame; the child's hash
    /// is already on the arena where [`Frame::finish`] reads it.
    fn absorb(&mut self, count: usize) {
        self.node_count = self.node_count.saturating_add(count);
    }

    /// The finished node's fingerprint, retaining its extent and mass.
    fn fingerprint(&self, hash: [u8; 32]) -> Fingerprint {
        Fingerprint {
            hash,
            file_id: self.node.file_id,
            byte_range: self.node.byte_range,
            node_count: self.node_count,
        }
    }

    /// Closes the frame: digests the node over its children's arena hashes,
    /// emits a [`Fingerprint`] when the subtree qualifies, then replaces the
    /// children's arena run with this node's own hash.
    fn finish(
        self,
        min_nodes: usize,
        visit: &mut impl FnMut(&NormalizedNode, Fingerprint),
        hashes: &mut Vec<[u8; 32]>,
    ) -> ([u8; 32], usize) {
        let hash = digest_node(self.node, hashes.get(self.hash_base..).unwrap_or(&[]));
        if self.node_count >= min_nodes && !self.boilerplate && !self.viewless {
            visit(self.node, self.fingerprint(hash));
        }
        hashes.truncate(self.hash_base);
        hashes.push(hash);
        (hash, self.node_count)
    }
}

/// Digests one node: its kind, the separator, then `child_hashes` in order
/// — byte-for-byte the digest input of the original recursive walk, which is
/// what keeps every persisted fingerprint and report hash stable.
fn digest_node(node: &NormalizedNode, child_hashes: &[[u8; 32]]) -> [u8; 32] {
    let mut hasher = Hasher::new();
    let _ = hasher.update(node.kind.as_bytes());
    let _ = hasher.update(b"\0");
    for child_hash in child_hashes {
        let _ = hasher.update(child_hash);
    }
    hasher.finalize().into()
}

/// Advances the top frame: descend into its next child, or report it done.
fn next_step<'tree>(stack: &mut [Frame<'tree>]) -> Option<Step<'tree>> {
    let frame = stack.last_mut()?;
    match frame.node.children().get(frame.next_child) {
        Some(child) => {
            frame.next_child = frame.next_child.saturating_add(1);
            Some(Step::Descend(child, frame.boilerplate))
        }
        None => Some(Step::Finish),
    }
}

/// The bottom-up merkle hash of `node`, matching [`collect_fingerprints`].
///
/// Iterative for the same reason as [`hash_and_collect`], whose scheme it
/// shares — one hash definition, so a change to either cannot drift them
/// apart. Callers invoking this per sibling thread one [`HashScratch`]
/// through so repeated calls reuse the same buffers.
#[must_use]
pub(crate) fn subtree_hash<'tree>(
    node: &'tree NormalizedNode,
    scratch: &mut HashScratch<'tree>,
) -> [u8; 32] {
    let mut discarded = Vec::new();
    let (hash, _count) = hash_and_collect(
        node,
        usize::MAX,
        &mut |_, fingerprint| discarded.push(fingerprint),
        None,
        true,
        scratch,
    );
    hash
}

/// True when the synthetic `__file__` root is denied a view of its own
/// ([PIPELINE-FINGERPRINT-MERKLE-ROOT]). It is still hashed — its
/// children's hashes fold into it — but no fingerprint is emitted for it.
///
/// The root is a view by default: a module copied whole, import line and
/// all, is one duplication at the extent of the file, and the Python and
/// JavaScript suites pin it there (`python_inherited_contract_boundary`,
/// `js_ts_extensions`, `verbatim_subgroup_survives_noise`,
/// `js_ts_false_positive_filters`). Two cases deny it a view:
///
/// - It re-describes its only child ([`re_describes_only_child`]).
///   [PIPELINE-NORMALIZE-AST] gives the root the extent of the nodes
///   normalisation kept, so a file holding a single declaration yields a
///   root whose byte range — and therefore whose source text — is
///   identical to that declaration's. Fingerprinting both reports one
///   region twice: it double-counts in `clusters_total` and the
///   duplication metric, and because the two spans carry byte-identical
///   text the embedding pass scores them a perfect match *inside a single
///   file*, seeding clusters through transitive closure that describe no
///   duplication at all. Pinned by `deslop::issue_343_sum_clamp_saturation`.
/// - The file carries the prologue its language mandates
///   ([`holds_whole_file_scaffolding`]). Go's `package` clause is dictated
///   by the directory the file lives in, not chosen and copied by an
///   author, so a whole-file view claims it as duplication — and being the
///   widest range in its file it would win the same-file collapse of
///   [PIPELINE-CLUSTER-EXACT-SCOPE] over the declaration actually copied:
///   `alpha.go:1-13` against `beta.go:1-13`, `package` clause included,
///   and `json_report.go:1-55` against a two-function run of its
///   counterpart. The root's children and the sibling pass carry the copy
///   instead. Pinned by the Go scope contract every Go suite calls
///   (`deslop::common::go_scope`) and `cluster_extent_alignment`. A C
///   translation unit holding an `#include` or `#define` is denied a view
///   for the same reason: that scaffolding is never clone evidence, yet the
///   whole-file view opens on it and pairs it, with everything after it,
///   against a run of functions elsewhere. Pinned by
///   `c_cluster_occurrences_never_pair_a_whole_file_with_a_function_run`.
pub(crate) fn is_viewless_root(language: Option<&str>, node: &NormalizedNode) -> bool {
    node.kind == FILE_KIND
        && (re_describes_only_child(node) || holds_whole_file_scaffolding(language, node))
}

/// [PIPELINE-FINGERPRINT-MERKLE-TYPE-REFERENCE] A Rust type reference has no
/// copied implementation of its own. Keep its full hash and count in the
/// enclosing declaration or expression, without reporting the annotation alone.
fn is_type_reference(language: Option<&str>, node: &NormalizedNode) -> bool {
    language == Some("rust")
        && matches!(
            node.kind,
            "generic_type"
                | "type_arguments"
                | "reference_type"
                | "pointer_type"
                | "array_type"
                | "tuple_type"
                | "function_type"
                | "scoped_type_identifier"
        )
}

/// True when a single child covers the root's whole extent, so the root
/// adds nothing to it.
fn re_describes_only_child(node: &NormalizedNode) -> bool {
    matches!(node.children(), [only] if only.byte_range == node.byte_range)
}

/// True when a top-level child of the root is scaffolding a whole-file view
/// would claim as duplication ([`is_whole_file_scaffolding`]): Go's mandated
/// `package` clause, or a C `#include` / `#define`.
fn holds_whole_file_scaffolding(language: Option<&str>, node: &NormalizedNode) -> bool {
    language.is_some_and(|lang| {
        node.children()
            .iter()
            .any(|child| is_whole_file_scaffolding(lang, child.kind))
    })
}

#[cfg(test)]
mod tests;

/// Half-open overlap test on two fingerprints' byte ranges.
pub(crate) fn ranges_overlap(left: &Fingerprint, right: &Fingerprint) -> bool {
    left.byte_range.start < right.byte_range.end && right.byte_range.start < left.byte_range.end
}

/// Returns true for one literal-data element inside a literal-only block.
pub(crate) fn is_literal_data_item(node: &NormalizedNode) -> bool {
    node.kind == LITERAL_KIND || is_literal_data_subtree(node)
}

/// Returns true for Python-style literal-only data containers.
pub(crate) fn is_literal_data_subtree(node: &NormalizedNode) -> bool {
    is_literal_data_carrier(node.kind)
        && !node.children().is_empty()
        && node.children().iter().all(is_literal_data_item)
}

/// Returns true for normalized node kinds that only arrange literal data.
fn is_literal_data_carrier(kind: &str) -> bool {
    matches!(kind, "dictionary" | "pair" | "list" | "tuple" | "set")
}

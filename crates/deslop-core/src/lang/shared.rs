//! Shared language-parser plumbing.
//!
//! Every [`LanguageParser`](crate::lang::LanguageParser) walks the
//! tree-sitter tree, applies the kind classification its
//! [`LanguageSpec`] tables describe ([PIPELINE-LANG-TRAIT]), and produces a
//! [`NormalizedNode`]. The walking and kind interning are identical across
//! languages — only the tables differ — so this module centralises the
//! shared machinery and a new language is one `static LanguageSpec` (see
//! [`crate::lang::csharp`], [`crate::lang::rust_lang`], [`crate::lang::python`]).

use tree_sitter::{Language, Node, Parser, Tree};

use crate::{
    ast::{ByteRange, NormalizedNode},
    error::CoreError,
    lang::{
        bash::is_empty_heredoc_text,
        c::{contextual_kind, is_whole_type_name},
        operators::{named_operator_leaf, operator_field_leaf},
        LanguageSpec,
    },
    state::FileId,
};

/// Synthetic kind assigned to the normalised root of every parse tree.
/// Keeps per-file roots visibly distinct from any grammar-produced kind,
/// which matters because the root is the only node whose `kind` is
/// language-independent.
pub const FILE_KIND: &str = "__file__";
/// Normalised identifier placeholder. Language parsers collapse
/// identifier-like raw kinds to this value so Type-2 renamed clones
/// fingerprint identically.
pub const IDENTIFIER_KIND: &str = "__ident__";
/// Normalised literal placeholder. Language parsers collapse string /
/// numeric / char / bool / null literal raw kinds to this value so
/// constant edits do not perturb the fingerprint.
pub const LITERAL_KIND: &str = "__literal__";

/// Maximum nesting depth of a normalised AST. Files whose tree-sitter tree
/// nests deeper than this are rejected with [`CoreError::AstTooDeep`], so a
/// pathologically deep file is skipped rather than analysed (#168).
///
/// This is a bound on work, not a stack-safety mechanism, and it must not be
/// used as one. It was: the merkle walk recursed with a ~1.9 KB
/// `blake3::Hasher` live per frame, so ~450 accepted levels exhausted a 1 MB
/// stack and killed the process — the guard sat *above* the overflow point
/// and admitted exactly the files that crashed. Lowering it to 150 hid that
/// by skipping 36 real `dotnet/fsharp` files, converting a crash into silent
/// false negatives. The walks are iterative instead
/// ([`crate::fingerprint`]), so depth no longer consumes stack and this
/// value is free to bound work alone.
pub const MAX_AST_DEPTH: usize = 500;

/// What one normalising walk reads at every node: the bytes the tree was
/// parsed from, the file it belongs to and the language's kind tables
/// ([PIPELINE-NORMALIZE-AST]).
#[derive(Debug, Clone, Copy)]
pub struct Walk<'src> {
    /// The bytes `tree` was parsed from. Only a named operator leaf reads
    /// them ([PIPELINE-NORMALIZE-AST-OPERATOR]).
    pub source: &'src [u8],
    /// The file every produced node carries.
    pub file_id: FileId,
    /// The language's kind tables.
    pub spec: &'static LanguageSpec,
}

impl<'src> Walk<'src> {
    /// A walk over `source` for `file_id` under `spec`.
    #[must_use]
    pub const fn new(source: &'src [u8], file_id: FileId, spec: &'static LanguageSpec) -> Self {
        Self {
            source,
            file_id,
            spec,
        }
    }
}

/// Parses `source` with `language` and returns the tree-sitter
/// [`Tree`]. Wraps the two possible failure modes in [`CoreError`]
/// variants so language plug-ins never call into `panic!`.
///
/// # Errors
///
/// - [`CoreError::GrammarLoad`] if the compiled grammar cannot be bound
///   to a new [`Parser`].
/// - [`CoreError::ParseFailed`] if tree-sitter returns `None`.
pub fn parse_source(
    language_id: &'static str,
    language: &Language,
    source: &[u8],
) -> Result<Tree, CoreError> {
    let mut parser = Parser::new();
    parser
        .set_language(language)
        .map_err(|source| CoreError::GrammarLoad {
            language: language_id,
            source,
        })?;
    parser.parse(source, None).ok_or(CoreError::ParseFailed {
        language: language_id,
    })
}

/// Walks `tree`'s named children, applies `walk.spec`'s kind mapping to each,
/// and wraps the result in a `__file__`-rooted [`NormalizedNode`]. Returns
/// a complete normalised AST ready for fingerprinting
/// ([PIPELINE-NORMALIZE-AST]).
///
/// # Errors
///
/// Returns [`CoreError::AstTooDeep`] when the tree nests deeper than
/// [`MAX_AST_DEPTH`], so a pathologically deep file is skipped rather than
/// overflowing the pipeline's recursive walks.
pub fn build_normalised_root(tree: &Tree, walk: Walk<'_>) -> Result<NormalizedNode, CoreError> {
    let root = tree.root_node();
    let children = normalise_children(root, FILE_KIND, walk, 1)?;
    Ok(file_root(root, children, walk.file_id))
}

/// The synthetic `__file__` root over already-normalised top-level
/// `children`, spanning only what they retained.
pub(super) fn file_root(
    root: Node<'_>,
    children: Vec<NormalizedNode>,
    file_id: FileId,
) -> NormalizedNode {
    let span = retained_span(&children).unwrap_or_else(|| ByteRange {
        start: root.start_byte(),
        end: root.end_byte(),
    });
    NormalizedNode::new(FILE_KIND, children, span, file_id)
}

/// The extent of the nodes normalisation actually kept
/// ([PIPELINE-NORMALIZE-AST]).
///
/// `__file__` is a synthetic root, not real syntax, so its span must be
/// what it contains. Tree-sitter's parse root spans leading and trailing
/// trivia — a licence header, a padding comment block — that
/// [`normalise_node`] has already dropped, so inheriting it reports
/// bytes contributing zero nodes to the match: a whole-file occurrence
/// then opens on comments instead of the code it duplicates, and its
/// range no longer tracks the edit that moved that code.
///
/// Real nodes keep their own span. A class's braces belong to the
/// duplication even when a comment sits between them, so this narrowing
/// applies to the synthetic root alone. `None` when the file normalised
/// to nothing.
fn retained_span(children: &[NormalizedNode]) -> Option<ByteRange> {
    let start = children.iter().map(|child| child.byte_range.start).min()?;
    let end = children.iter().map(|child| child.byte_range.end).max()?;
    Some(ByteRange { start, end })
}

/// Recursively normalises one tree-sitter [`Node`] at nesting `depth`,
/// classifying kinds through `spec`. Returns `Ok(None)` when the spec
/// drops the node (trivia / comments / per-language noise) or the node is
/// heredoc text spanning no bytes ([`is_empty_heredoc_text`]), and
/// [`CoreError::AstTooDeep`] when `depth` exceeds [`MAX_AST_DEPTH`] — the
/// depth guard bounds every downstream recursive walk by rejecting the
/// file at its single construction chokepoint.
pub(super) fn normalise_node(
    node: Node<'_>,
    walk: Walk<'_>,
    depth: usize,
) -> Result<Option<NormalizedNode>, CoreError> {
    if depth > MAX_AST_DEPTH {
        return Err(CoreError::AstTooDeep {
            language: walk.spec.id,
            limit: MAX_AST_DEPTH,
        });
    }
    let Some(kind) = walk.spec.normalise_kind(node.kind()) else {
        return Ok(None);
    };
    let kind = contextual_kind(walk.spec.id, node, kind);
    if is_empty_heredoc_text(node) {
        // `tree-sitter-bash` closes every heredoc that ends on an expansion
        // with an empty `heredoc_content`. Every other empty literal stays:
        // an emptied string keeps the shape of the string it was copied
        // from ([PIPELINE-NORMALIZE-AST]).
        return Ok(None);
    }
    let children = if is_whole_type_name(node.kind()) {
        Vec::new()
    } else {
        normalise_children(node, kind, walk, depth)?
    };
    Ok(Some(NormalizedNode::new(
        kind,
        children,
        ByteRange {
            start: node.start_byte(),
            end: node.end_byte(),
        },
        walk.file_id,
    )))
}

/// Normalises every child of `node` — named children through
/// [`normalise_node`], anonymous ones through [`operator_field_leaf`]
/// ([PIPELINE-NORMALIZE-AST-OPERATOR]). A named child the grammar put in
/// an operator field is an operator too and keeps its spelling
/// ([`named_operator_leaf`]).
///
/// `parent_kind` is the kind `node` *normalised to*, never its raw
/// grammar kind. [`operator_field_leaf`] reads it to recognise a literal
/// in any language at once, rather than enumerating `regex`, `string`,
/// `template_string` and their equivalent in every grammar.
///
/// A literal's *named* parts are deliberately kept. Collapsing them into
/// the parent looks tidy and is an accuracy defect: [FUSED-CONTENT-GATE]
/// reads the frontier's literal leaves as content evidence, so erasing
/// them erases the only thing separating "same shape, different content"
/// from "same code". Measured on `js-async`, where two functions calling
/// different endpoints were promoted from `structural_only` to
/// `nearly_identical` at `token_jaccard = 1.00` once their route literals
/// stopped reaching the frontier. What must not survive is the framing
/// *punctuation* between those parts, which `operator_field_leaf` drops.
///
/// The two are collected in one pass over `children`, not two, so an
/// operator keeps its position between its operands. A frontier that
/// listed `alpha`, `beta`, `+` rather than `alpha`, `+`, `beta` would
/// still detect the change, but it would stop aligning positionally
/// with a member whose operand count differs.
fn normalise_children(
    node: Node<'_>,
    parent_kind: &'static str,
    walk: Walk<'_>,
    depth: usize,
) -> Result<Vec<NormalizedNode>, CoreError> {
    let mut children = Vec::new();
    let mut cursor = node.walk();
    for (index, child) in node.children(&mut cursor).enumerate() {
        let normalised = if child.is_named() {
            normalise_named(node, parent_kind, (child, index), walk, depth)?
        } else {
            operator_field_leaf(node, parent_kind, child, index, walk.file_id, walk.spec.id)
        };
        if let Some(child_node) = normalised {
            children.push(child_node);
        }
    }
    Ok(children)
}

/// One named child at `index` of `node`: an operator leaf when the grammar
/// put it in an operator field ([`named_operator_leaf`]), otherwise its
/// own normalised subtree.
fn normalise_named(
    node: Node<'_>,
    parent_kind: &'static str,
    (child, index): (Node<'_>, usize),
    walk: Walk<'_>,
    depth: usize,
) -> Result<Option<NormalizedNode>, CoreError> {
    let operator = named_operator_leaf(node, parent_kind, child, index, walk);
    if operator.is_some() {
        return Ok(operator);
    }
    normalise_node(child, walk, depth.saturating_add(1))
}

/// Interns `raw` into the process's one `&'static str` for it
/// ([LIVE-SCHEDULER-HEAP-STEADY]). A thread-local cache answers repeat
/// kinds without the shared lock; it holds borrowed names only, so a
/// worker thread that exits frees it and leaves no copy behind.
#[must_use]
pub fn intern_kind(raw: &str) -> &'static str {
    KIND_INTERNER.with(|cache| intern(&mut cache.borrow_mut(), raw))
}

thread_local! {
    static KIND_INTERNER: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Returns the canonical `&'static str` for `raw`, asking the
/// process-wide table once per kind this thread has not seen.
fn intern(entries: &mut Vec<&'static str>, raw: &str) -> &'static str {
    if let Some(existing) = entries.iter().find(|stored| **stored == raw) {
        return existing;
    }
    let shared = crate::state::kind_name(raw);
    entries.push(shared);
    shared
}

//! Per-argument shape extraction for the literal-variation call filter
//! ([CLONE-NOISE-LITERAL-VARIATION-CALLS]): classifying each argument
//! node into the [`ArgShape`] summary the parent module compares across
//! cluster members. Split from the parent, which owns the call-shape
//! types and the cluster-level rules.

use tree_sitter::Node;

use super::{
    super::{constant_table::is_literal_value, helpers::kind_bytes},
    callee::{call_callee_digest, CalleeDigest},
    ArgShape,
};
use crate::ast::named_children;

/// Walks the named children of the call's `arguments`/`argument_list`
/// node and produces one [`ArgShape`] per argument.
pub(super) fn collect_argument_shapes(
    call: Node<'_>,
    source: &[u8],
    language: &str,
) -> (Vec<ArgShape>, Vec<Option<Vec<u8>>>) {
    let Some(args) = call
        .child_by_field_name("arguments")
        .or_else(|| call.child_by_field_name("argument_list"))
    else {
        return (Vec::new(), Vec::new());
    };
    let mut shapes = Vec::new();
    let mut keywords = Vec::new();
    for arg in named_children(args) {
        shapes.push(arg_shape(arg, source, language));
        keywords.push(keyword_name(arg, source));
    }
    (shapes, keywords)
}

/// Classifies one argument node into [`ArgShape`].
pub(super) fn arg_shape(node: Node<'_>, source: &[u8], language: &str) -> ArgShape {
    let inner = unwrap_argument(node);
    if let Some(bytes) = string_literal_bytes(inner, source) {
        return ArgShape::StringLiteral(bytes, is_interpolated(inner));
    }
    if language == "java" {
        if let Some(bytes) = plain_string_concat_bytes(inner, source) {
            return ArgShape::StringLiteral(bytes, false);
        }
    }
    if let Some(bytes) = literal_collection_bytes(inner, source, language) {
        return ArgShape::StringLiteral(bytes, false);
    }
    if let Some((callee, payload)) = literal_wrapper_parts(inner, source, language) {
        return ArgShape::LiteralWrapper(callee, payload);
    }
    if carries_statements(inner) {
        return ArgShape::Body;
    }
    ArgShape::Other
}

/// True when the argument's subtree holds a statement-shaped node — the
/// body of a test case, a callback block — so the argument is authored
/// logic rather than payload ([CLONE-NOISE-LITERAL-VARIATION-CALLS]).
fn carries_statements(node: Node<'_>) -> bool {
    super::is_statement_shape(node.kind())
        || named_children(node).into_iter().any(carries_statements)
}

/// True when the string node embeds an interpolation — a Python
/// f-string, a JS/TS template substitution — so its text is authored
/// code choosing data rather than data handed to a parameterisable
/// family (gh #467).
fn is_interpolated(node: Node<'_>) -> bool {
    use crate::ast::named_children;

    named_children(node).iter().any(|child| {
        matches!(
            child.kind(),
            "interpolation" | "template_substitution" | "string_interpolation"
        )
    })
}

/// Raw bytes of an argument that is a **pure literal collection
/// carrying text** — `["a", "b"]`, `{ kind: "record", width: 4 }`,
/// `("alpha", 1)`. Such an argument is test data passed inline, exactly
/// like a bare string literal, and reading it as an opaque `Other`
/// blinded the filter to the only position a family varied in
/// (gh #284/#285: `buildSchema({ kind: "record", … })` per scenario).
///
/// Deliberately **not** every literal. A bare number is how a real clone
/// spells the one parameter it should have been given —
/// `applyDiscount(0.1)` against `applyDiscount(0.2)` is a clone worth
/// reporting, not scaffolding — so a payload qualifies only when it is a
/// collection *and* it carries at least one string. Purity is
/// [`is_literal_value`], the same predicate
/// [CLONE-NOISE-CONSTANT-TABLE] uses, so an element that is a call or a
/// name disqualifies the whole argument.
fn literal_collection_bytes(node: Node<'_>, source: &[u8], language: &str) -> Option<Vec<u8>> {
    let is_collection = matches!(
        node.kind(),
        "list"
            | "tuple"
            | "set"
            | "dictionary"
            | "array"
            | "object"
            | "array_expression"
            | "tuple_expression"
    );
    if !is_collection || !is_literal_value(language, node) || !carries_string_leaf(node) {
        return None;
    }
    source
        .get(node.start_byte()..node.end_byte())
        .map(<[u8]>::to_vec)
}

/// Raw bytes of an argument that is a **call wrapping literal payload** —
/// `PathBuf::from("stored.rs")`, `String::from("x")`, `Uri.parse("…")`.
/// The callee builds a value the language has no literal syntax for, and
/// the authored data is the string inside it; the wrapper is spelling,
/// not logic. Reading it as an opaque `Other` left a registry run with
/// no varying position at all — every registration looked invariant
/// while the only thing that differed sat one node deeper — so the
/// scaffolding rule could never explain the run that precedes it.
///
/// Guarded exactly like [`literal_collection_bytes`]: every argument of
/// the wrapper must itself be a literal value, and at least one must
/// carry a string. `Money::new(0.1)` against `Money::new(0.2)` therefore
/// stays `Other`, because a bare number is how a real clone spells the
/// one parameter it should have been given.
fn literal_wrapper_parts(
    node: Node<'_>,
    source: &[u8],
    language: &str,
) -> Option<(CalleeDigest, Vec<u8>)> {
    if !super::call_kinds(language).contains(&node.kind()) || subtree_is_interpolated(node) {
        return None;
    }
    let arguments = node
        .child_by_field_name("arguments")
        .or_else(|| node.child_by_field_name("argument_list"))?;
    let payload = named_children(arguments);
    let literal = payload
        .iter()
        .all(|argument| is_literal_value(language, unwrap_argument(*argument)));
    if payload.is_empty() || !literal || !payload.iter().copied().any(carries_string_leaf) {
        return None;
    }
    let callee = call_callee_digest(node, source, language)?;
    Some((callee, node_bytes(arguments, source)?))
}

/// The exact source bytes a node covers.
fn node_bytes(node: Node<'_>, source: &[u8]) -> Option<Vec<u8>> {
    source
        .get(node.start_byte()..node.end_byte())
        .map(<[u8]>::to_vec)
}

/// Whether an interpolation appears anywhere under `node`. A wrapper
/// holding one is refused outright, keeping gh #467's rule: authored
/// interpolation is code choosing data, and wrapping it in a constructor
/// does not turn it back into a parameterisable family's payload.
fn subtree_is_interpolated(node: Node<'_>) -> bool {
    if matches!(
        node.kind(),
        "interpolation" | "template_substitution" | "string_interpolation"
    ) {
        return true;
    }
    named_children(node)
        .into_iter()
        .any(subtree_is_interpolated)
}

/// True when the subtree holds at least one string-literal leaf.
fn carries_string_leaf(node: Node<'_>) -> bool {
    if string_literal_bytes(node, &[]).is_some() || is_string_kind(node.kind()) {
        return true;
    }
    named_children(node).into_iter().any(carries_string_leaf)
}

/// Strips a C# `argument` wrapper, or a Python `keyword_argument`'s
/// `name=` prefix, down to the inner expression so the
/// literal-detection match arms below see the same shapes regardless of
/// language.
///
/// The keyword case is gh #103's third miss-class: every call site of an
/// already-extracted helper passes its payload by keyword
/// (`_post_turn(client, key, message="…", conversation_id=None)`), so
/// every varying literal sat behind a `keyword_argument` node and the
/// filter measured *no* string arguments at all. The keyword **name**
/// does not travel with the value — [`keyword_name`] captures it into
/// the call header instead, so `f(alpha="x")` and `f(beta="x")` stay
/// different call shapes rather than reading as one shape with a varying
/// literal.
fn unwrap_argument(node: Node<'_>) -> Node<'_> {
    if node.kind() == "argument" {
        if let Some(child) = node.named_child(0) {
            return child;
        }
    }
    if node.kind() == "keyword_argument" {
        if let Some(value) = node.child_by_field_name("value") {
            return value;
        }
    }
    node
}

/// The keyword an argument is passed under, when it is passed by
/// keyword at all. Part of the call *header*, never of its payload: two
/// calls that name different parameters are two different call shapes,
/// whatever literals they carry.
fn keyword_name(node: Node<'_>, source: &[u8]) -> Option<Vec<u8>> {
    if node.kind() != "keyword_argument" {
        return None;
    }
    let name = node.child_by_field_name("name")?;
    source
        .get(name.start_byte()..name.end_byte())
        .map(<[u8]>::to_vec)
}

/// Returns the bytes of `node` when it is a string-literal-like leaf.
/// Covers Python plain `string`, f-string, and C# `string_literal` /
/// `interpolated_string_expression` so f-string template differences
/// count as literal variation.
fn string_literal_bytes(node: Node<'_>, source: &[u8]) -> Option<Vec<u8>> {
    kind_bytes(node, source, is_string_kind)
}

/// Concatenated leaf bytes of a `+`-joined chain of plain, non-interpolated
/// string literals — Java's multi-line `"<table>\n" + "</table>"` idiom
/// ([CLONE-NOISE-LITERAL-VARIATION-CALLS]). Inter-line whitespace and `+`
/// tokens are excluded so identical multi-line strings indented differently
/// still compare equal; any non-`+` operator, identifier, call, or
/// interpolation disqualifies the chain.
fn plain_string_concat_bytes(node: Node<'_>, source: &[u8]) -> Option<Vec<u8>> {
    if !is_plain_string_concat(node, source) {
        return None;
    }
    let mut leaves = Vec::new();
    collect_plain_string_leaves(node, source, &mut leaves)?;
    Some(leaves)
}

/// Appends the source bytes of every plain string literal leaf in a validated
/// `+`-concatenation chain in left-to-right order.
fn collect_plain_string_leaves(node: Node<'_>, source: &[u8], out: &mut Vec<u8>) -> Option<()> {
    if is_string_kind(node.kind()) {
        out.extend_from_slice(source.get(node.start_byte()..node.end_byte())?);
        return Some(());
    }
    let left = node.child_by_field_name("left")?;
    let right = node.child_by_field_name("right")?;
    collect_plain_string_leaves(left, source, out)?;
    collect_plain_string_leaves(right, source, out)
}

/// True when `node` is a `+` `binary_expression` whose left and right
/// operands are plain non-interpolated string literals or nested `+`-chains.
fn is_plain_string_concat(node: Node<'_>, source: &[u8]) -> bool {
    if node.kind() != "binary_expression" {
        return false;
    }
    let plus = node
        .child_by_field_name("operator")
        .and_then(|op| source.get(op.start_byte()..op.end_byte()))
        == Some(b"+");
    let left = node.child_by_field_name("left");
    let right = node.child_by_field_name("right");
    plus && left.is_some_and(|side| is_plain_string_operand(side, source))
        && right.is_some_and(|side| is_plain_string_operand(side, source))
}

/// One leaf or nested `+`-concatenation inside a plain string chain.
fn is_plain_string_operand(node: Node<'_>, source: &[u8]) -> bool {
    (is_string_kind(node.kind()) && !is_interpolated(node)) || is_plain_string_concat(node, source)
}

/// Tree-sitter node kinds that spell a string literal in one of the
/// supported grammars, including the interpolated forms whose template
/// text is itself the varying payload.
fn is_string_kind(kind: &str) -> bool {
    matches!(
        kind,
        "string"
            | "concatenated_string"
            | "string_literal"
            | "raw_string_literal"
            | "verbatim_string_literal"
            | "interpolated_string_expression"
            | "template_string"
    )
}

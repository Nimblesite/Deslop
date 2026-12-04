use tree_sitter::Node;

use super::{
    super::{
        helpers::{field_of_kind, node_bytes, of_kind, parse_member},
        node_intersects_range, Snippet,
    },
    struct_fields,
};
use crate::ast::{named_children, ByteRange};

/// Kinds that carry no logic of their own: a bare name handing the bound
/// idiom back, and comments.
const INERT_KINDS: &[&str] = &["identifier", "line_comment", "block_comment"];

/// Returns true when the `.iter().map(|x| x.field.method(...)).collect()`
/// chain is all the logic `snippet` holds: the chain itself, a piece of
/// it, or statements that only bind it and hand the binding back. A
/// member that merely contains the chain among other logic is not the
/// idiom ([CLONE-NOISE-RUST-ITER-COLLECT]).
pub(super) fn snippet_is_iter_collect_idiom(snippet: &Snippet<'_>) -> bool {
    let Some((tree, range)) = parse_member(snippet) else {
        return false;
    };
    let mut idioms = 0_usize;
    idiom_carries(tree.root_node(), range, snippet.source, &mut idioms) && idioms > 0
}

/// Whether everything `node` holds inside `range` is the idiom or inert,
/// counting each idiom chain met into `idioms`.
fn idiom_carries(node: Node<'_>, range: ByteRange, source: &[u8], idioms: &mut usize) -> bool {
    if !node_intersects_range(node, range) {
        return true;
    }
    if node.kind() == "call_expression" && call_is_iter_collect_idiom(node, source) {
        *idioms = idioms.saturating_add(1);
        return true;
    }
    let inside = node.start_byte() >= range.start && node.end_byte() <= range.end;
    match logic_children(node, inside) {
        Some(children) => children
            .into_iter()
            .all(|child| idiom_carries(child, range, source, idioms)),
        None => is_inert(node, range),
    }
}

/// Whether a unit the range covers whole carries no logic: an inert kind,
/// or a struct that is only field declarations — a data shape, noise in
/// its own right ([CLONE-NOISE-RUST-STRUCT-FIELDS]).
fn is_inert(node: Node<'_>, range: ByteRange) -> bool {
    INERT_KINDS.contains(&node.kind())
        || (node.kind() == "struct_item"
            && struct_fields::struct_body_in_range_is_all_fields(node, range))
}

/// The children that hold `node`'s logic, or `None` when `node` is a unit
/// the range covers whole and that is not a plain wrapper. A function is
/// its body and a `let` is its value; a block, an expression statement and
/// any node the range only cuts into are all of their children.
fn logic_children(node: Node<'_>, inside: bool) -> Option<Vec<Node<'_>>> {
    match (node.kind(), inside) {
        ("function_item", true) => node.child_by_field_name("body").map(|body| vec![body]),
        ("let_declaration", true) => node.child_by_field_name("value").map(|value| vec![value]),
        ("block" | "expression_statement", true) | (_, false) => Some(named_children(node)),
        _ => None,
    }
}

/// Returns true when `call` is a `.collect()` / `.collect::<...>()` call
/// whose receiver is `.iter().map(<single-method-closure>)`.
fn call_is_iter_collect_idiom(call: Node<'_>, source: &[u8]) -> bool {
    let Some(map_call) = iter_collect_map_call(call, source) else {
        return false;
    };
    let Some(arguments) = map_call.child_by_field_name("arguments") else {
        return false;
    };
    closure_body_is_field_method_call(arguments, source)
}

/// The `.map(...)` call of the idiom: `call` collects the receiver of a
/// `.map(...)` whose own receiver starts with a no-argument `.iter()` call.
fn iter_collect_map_call<'tree>(call: Node<'tree>, source: &[u8]) -> Option<Node<'tree>> {
    let collect_function = call.child_by_field_name("function")?;
    let map_call = receiver_for_method(collect_function, source, "collect")?;
    let map_function = called_function(map_call)?;
    let iter_call = receiver_for_method(map_function, source, "map")?;
    let iter_function = called_function(iter_call)?;
    let _iter = receiver_for_method(iter_function, source, "iter")?;
    Some(map_call)
}

/// The function a `call_expression` calls.
fn called_function(call: Node<'_>) -> Option<Node<'_>> {
    of_kind(call, "call_expression")?.child_by_field_name("function")
}

/// Returns the receiver expression when `function` is a `field_expression`
/// or `generic_function` selecting the named method (e.g. `collect` or
/// `collect::<Vec<_>>`).
fn receiver_for_method<'tree>(
    function: Node<'tree>,
    source: &[u8],
    name: &str,
) -> Option<Node<'tree>> {
    let selector = match function.kind() {
        "generic_function" => function.child_by_field_name("function")?,
        _ => function,
    };
    let selector = of_kind(selector, "field_expression")?;
    let field = field_of_kind(selector, "field", "field_identifier")?;
    if node_bytes(field, source)? != name.as_bytes() {
        return None;
    }
    selector.child_by_field_name("value")
}

/// Returns true when the call's `arguments` is exactly one closure whose
/// body is a `closure_arg.field.method(...)` call expression.
fn closure_body_is_field_method_call(arguments: Node<'_>, source: &[u8]) -> bool {
    let closures: Vec<Node<'_>> = named_children(arguments)
        .into_iter()
        .filter(|child| child.kind() == "closure_expression")
        .collect();
    let [closure] = closures.as_slice() else {
        return false;
    };
    let Some(closure_arg) = sole_closure_parameter_bytes(*closure, source) else {
        return false;
    };
    let Some(body) = closure.child_by_field_name("body") else {
        return false;
    };
    closure_body_matches_field_method(body, source, closure_arg)
}

/// Returns the bytes of the single identifier parameter declared by the
/// closure, or `None` when the closure has zero / multiple / non-trivial
/// parameters (we only suppress single-arg field projections).
fn sole_closure_parameter_bytes<'a>(closure: Node<'_>, source: &'a [u8]) -> Option<&'a [u8]> {
    let parameters = closure.child_by_field_name("parameters")?;
    let named = named_children(parameters);
    let [first] = named.as_slice() else {
        return None;
    };
    node_bytes(of_kind(*first, "identifier")?, source)
}

/// Returns true when `body` is exactly `<closure_arg>.<field>.<method>(...)`.
fn closure_body_matches_field_method(body: Node<'_>, source: &[u8], closure_arg: &[u8]) -> bool {
    let Some(function) = called_function(body) else {
        return false;
    };
    let Some(function) = of_kind(function, "field_expression") else {
        return false;
    };
    field_of_kind(function, "field", "field_identifier").is_some()
        && function
            .child_by_field_name("value")
            .is_some_and(|value| field_expression_projects_closure_arg(value, source, closure_arg))
}

/// Returns true when `node` is `<closure_arg>.<field>` (one field hop).
fn field_expression_projects_closure_arg(
    node: Node<'_>,
    source: &[u8],
    closure_arg: &[u8],
) -> bool {
    let Some(node) = of_kind(node, "field_expression") else {
        return false;
    };
    let Some(base) = field_of_kind(node, "value", "identifier") else {
        return false;
    };
    node_bytes(base, source) == Some(closure_arg)
        && field_of_kind(node, "field", "field_identifier").is_some()
}

//! Python-specific cluster filters.
//!
//! Suppresses false-positive clusters whose shape is fixed by Python or
//! pytest idioms rather than by the program under analysis. Pre-existing
//! idiom filters live in `python_idioms.rs`
//! and ORM-shaped filters live in `python_orm.rs` so each
//! file stays under the 500-LOC budget.
//!
//! Issues addressed (see parent `mod.rs` header):
//! - [CLONE-NOISE-PY-ASSERT-ONLY] — assert-only test bodies.
//! - [CLONE-NOISE-PY-DICT-FIXTURE] — small nested-dict literals
//!   across pytest fixture files.
//! - [CLONE-NOISE-PY-PYTEST-FIXTURE] — pytest fixture boilerplate.

use std::collections::BTreeSet;

use tree_sitter::Node;

use super::{
    enclosing_kind,
    helpers::{aspects_differ, distinct_cross_file_cluster, parse_member},
    is_multi_member_language_cluster, language_cluster_shapes, node_contains_kind,
    node_intersects_range,
    node_search::KindSearch,
    parse_for,
    python_dict_assert::{call_wraps_one_value, is_docstring_statement},
    spans_multiple_files, trimmed_snippet_range, Snippet,
};
use crate::{
    ast::{named_children, ByteRange},
    state::FileId,
};

#[cfg(test)]
mod tests;

/// The final identifier of every supported pytest fixture decorator.
const FIXTURE_DECORATOR_NAME: &[u8] = b"fixture";

/// Detects [CLONE-NOISE-PY-PYTEST-FIXTURE]: pytest fixture functions
/// that create ORM rows all repeat the same session setup shape. The
/// fixture is already the test abstraction, so surfacing those bodies as
/// refactor targets adds noise instead of useful duplication.
pub(super) fn is_pytest_fixture_boilerplate_cluster(snippets: &[Snippet<'_>]) -> bool {
    if !is_multi_member_language_cluster(snippets, "python") {
        return false;
    }
    spans_multiple_files(snippets.iter().map(|snippet| snippet.file_id))
        && snippets.iter().all(is_pytest_fixture_snippet)
}

/// Returns true when the snippet belongs to a Python function decorated
/// with `@fixture` or any dotted fixture decorator such as
/// `@pytest.fixture` / `@pytest_asyncio.fixture`.
fn is_pytest_fixture_snippet(snippet: &Snippet<'_>) -> bool {
    let Some(tree) = parse_for(snippet) else {
        return false;
    };
    let Some(range) = trimmed_snippet_range(snippet) else {
        return false;
    };
    match enclosing_python_function(tree.root_node(), range) {
        Some(function) => python_function_has_fixture_decorator(function, snippet.source),
        None => range_holds_only_fixtures(tree.root_node(), range, snippet.source),
    }
}

/// True when a range wider than one function covers whole definitions and
/// every one of them is fixture scaffolding: a run of fixtures, or a test
/// class that groups nothing but fixtures. Grouping adds no logic.
fn range_holds_only_fixtures(root: Node<'_>, range: ByteRange, source: &[u8]) -> bool {
    enclosing_kind(root, range, &["module", "block"])
        .is_some_and(|container| every_definition_is_fixture(container, range, source))
}

/// True when `container` holds at least one definition inside `range` and
/// each is a fixture, a class of fixtures, or the docstring above them.
fn every_definition_is_fixture(container: Node<'_>, range: ByteRange, source: &[u8]) -> bool {
    let mut definitions = named_children(container)
        .into_iter()
        .filter(|child| node_intersects_range(*child, range))
        .filter(|child| child.kind() != "comment" && !is_docstring_statement(*child))
        .peekable();
    definitions.peek().is_some()
        && definitions.all(|definition| is_fixture_definition(definition, source))
}

/// True for a decorated fixture function, or an undecorated class whose
/// body is nothing but them.
fn is_fixture_definition(definition: Node<'_>, source: &[u8]) -> bool {
    match definition.kind() {
        "decorated_definition" => named_children(definition)
            .into_iter()
            .find(|child| child.kind() == "function_definition")
            .is_some_and(|function| python_function_has_fixture_decorator(function, source)),
        "class_definition" => definition
            .child_by_field_name("body")
            .is_some_and(|body| every_definition_is_fixture(body, node_range(body), source)),
        _ => false,
    }
}

/// The byte range `node` covers.
fn node_range(node: Node<'_>) -> ByteRange {
    ByteRange {
        start: node.start_byte(),
        end: node.end_byte(),
    }
}

/// Finds the Python function containing a reported range, including the
/// common case where the range starts at the decorator and therefore
/// encloses the `function_definition` rather than sitting inside it.
fn enclosing_python_function(root: Node<'_>, range: ByteRange) -> Option<Node<'_>> {
    enclosing_kind(root, range, &["function_definition"]).or_else(|| {
        let decorated = enclosing_kind(root, range, &["decorated_definition"])?;
        named_children(decorated)
            .into_iter()
            .find(|child| child.kind() == "function_definition")
    })
}

/// [CLONE-NOISE-PY-PYTEST-FIXTURE] — inspect this function's own decorator
/// nodes so class indentation and multiline arguments do not hide fixtures.
fn python_function_has_fixture_decorator(function: Node<'_>, source: &[u8]) -> bool {
    function
        .parent()
        .filter(|parent| parent.kind() == "decorated_definition")
        .is_some_and(|parent| {
            named_children(parent)
                .into_iter()
                .filter(|child| child.kind() == "decorator")
                .filter_map(|decorator| named_children(decorator).into_iter().next())
                .any(|expression| is_fixture_decorator_expression(expression, source))
        })
}

/// Match only a bare or dotted fixture callee, never its argument contents.
fn is_fixture_decorator_expression(expression: Node<'_>, source: &[u8]) -> bool {
    let callee = if expression.kind() == "call" {
        expression.child_by_field_name("function")
    } else {
        Some(expression)
    };
    callee
        .filter(|callee| super::python_dict_assert::is_dotted_name(*callee))
        .map(|callee| callee.child_by_field_name("attribute").unwrap_or(callee))
        .is_some_and(|name| source.get(name.byte_range()) == Some(FIXTURE_DECORATOR_NAME))
}

/// Detects [CLONE-NOISE-PY-ASSERT-ONLY]: blocks consisting only of
/// Python `assert` statements across test files. Their AST/token shape
/// is intentionally repetitive, but the concrete asserted paths and
/// values differ.
pub(super) fn is_python_assertion_only_cluster(snippets: &[Snippet<'_>]) -> bool {
    distinct_cross_file_cluster(snippets, "python", is_python_assertion_only_snippet)
}

/// Returns true when one snippet's enclosing Python function body contains
/// only assertion statements within the reported range and no calls/control
/// flow setup.
fn is_python_assertion_only_snippet(snippet: &Snippet<'_>) -> bool {
    let Some(tree) = parse_for(snippet) else {
        return false;
    };
    let Some(range) = trimmed_snippet_range(snippet) else {
        return false;
    };
    let Some(function) = enclosing_kind(tree.root_node(), range, &["function_definition"]) else {
        return false;
    };
    let Some(body) = function.child_by_field_name("body") else {
        return false;
    };
    assert_only_body_in_range(body, range)
}

/// Walks `body` and returns true when every named child overlapping
/// `range` is an `assert_statement` with no nested call expressions.
fn assert_only_body_in_range(body: Node<'_>, range: ByteRange) -> bool {
    let mut saw_assert = false;
    for child in named_children(body) {
        if !node_intersects_range(child, range) {
            continue;
        }
        if child.kind() != "assert_statement" || node_contains_kind(child, "call") {
            return false;
        }
        saw_assert = true;
    }
    saw_assert
}

/// Returns true when the function's declared name starts with `prefix`.
pub(super) fn python_function_name_starts_with(
    function: Node<'_>,
    source: &[u8],
    prefix: &[u8],
) -> bool {
    let Some(name) = function.child_by_field_name("name") else {
        return false;
    };
    source
        .get(name.start_byte()..name.end_byte())
        .is_some_and(|bytes| bytes.starts_with(prefix))
}

/// Detects ****: small nested-dict literals appearing across
/// multiple pytest test files. Dict-literal fixtures in tests carry the
/// same AST shape and token alphabet (`name`, `description`, ...) but
/// encode unrelated request/response payloads. Fires only when every
/// member is inside a pytest `test_*` function and at least one member
/// uses a different set of dict keys.
pub(super) fn is_test_dict_literal_cluster(snippets: &[Snippet<'_>]) -> bool {
    language_cluster_shapes(snippets, "python", test_dict_literal_shape).is_some_and(|shapes| {
        spans_multiple_files(shapes.iter().map(|shape| shape.file_id))
            && aspects_differ(&shapes, |shape| &shape.keys)
    })
}

/// Per-member shape: the set of string keys declared by the dict
/// literal that encloses the reported range.
struct DictLiteralShape {
    /// File providing this member.
    file_id: FileId,
    /// Top-level string keys of the dict literal.
    keys: BTreeSet<Vec<u8>>,
}

/// Returns the [`DictLiteralShape`] for `snippet` when the reported
/// range covers exactly one dictionary literal sitting inside a pytest
/// `test_*` function. The dictionary is located by descending into the
/// range — `enclosing_kind` cannot find a node smaller than the range
/// itself.
fn test_dict_literal_shape(snippet: &Snippet<'_>) -> Option<DictLiteralShape> {
    let (tree, range) = parse_member(snippet)?;
    let root = tree.root_node();
    let function = enclosing_kind(root, range, &["function_definition"])?;
    if !python_function_name_starts_with(function, snippet.source, b"test_") {
        return None;
    }
    if range_asserts_computed_value(root, range) {
        return None;
    }
    let dict = sole_dictionary_in_range(root, range)?;
    let keys = dict_literal_top_level_keys(dict, snippet.source);
    if keys.is_empty() {
        return None;
    }
    Some(DictLiteralShape {
        file_id: snippet.file_id,
        keys,
    })
}

/// True when an assertion the range touches compares against a value the
/// test computes: `== reconcile_amount(...)` is logic beside the payload,
/// so the payload's differing keys cannot excuse the copy.
fn range_asserts_computed_value(root: Node<'_>, range: ByteRange) -> bool {
    KindSearch::intersecting(range, |kind| kind == "assert_statement")
        .nodes(root)
        .into_iter()
        .filter_map(|assertion| assertion.named_child(0))
        .filter(|subject| subject.kind() == "comparison_operator")
        .any(|comparison| {
            named_children(comparison)
                .into_iter()
                .skip(1)
                .any(holds_computing_call)
        })
}

/// True when some call in `operand` works its value out of several inputs.
fn holds_computing_call(operand: Node<'_>) -> bool {
    KindSearch::enclosed(node_range(operand), |kind| kind == "call")
        .with_nested_hits()
        .nodes(operand)
        .into_iter()
        .any(|call| !call_wraps_one_value(call))
}

/// Returns the single outer `dictionary` node fully enclosed by `range`,
/// or `None` when the range contains zero, more than one top-level
/// dictionary, or any non-dictionary value. Nested dictionaries (inside
/// `pair.value`) are not counted as additional outer dictionaries.
fn sole_dictionary_in_range(root: Node<'_>, range: ByteRange) -> Option<Node<'_>> {
    KindSearch::enclosed(range, |kind| kind == "dictionary").sole_node(root)
}

/// Returns the string keys of `dict` (`pair.key` children that are
/// string literals). Ignores non-string keys.
fn dict_literal_top_level_keys(dict: Node<'_>, source: &[u8]) -> BTreeSet<Vec<u8>> {
    let mut keys = BTreeSet::new();
    for pair in named_children(dict) {
        if pair.kind() != "pair" {
            continue;
        }
        let Some(key) = pair.child_by_field_name("key") else {
            continue;
        };
        if key.kind() != "string" {
            continue;
        }
        if let Some(bytes) = source.get(key.start_byte()..key.end_byte()) {
            let _inserted = keys.insert(bytes.to_vec());
        }
    }
    keys
}

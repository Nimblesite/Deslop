//! Parametric invariant test filter
//! ([CLONE-NOISE-PY-PARAMETRIC-INVARIANT-TESTS]).
//!
//! A family of `test_register_<variant>()` functions asserts one invariant
//! against each member of an enum (`Kind.K8S`, `Kind.DOCKER`): each test
//! name is its own spec point, so the family is not a refactor target.
//!
//! The family is proved, not guessed. A member is a parametric variant only
//! when another `test_*` function in its own file has the same body token for
//! token once enum-member accesses are masked, and the two bodies differ in
//! bytes, so it is the enum member alone that varies. A test body copied
//! into another module and edited has no such sibling and stays reported.
//! So does a family copied across files: members in different files must not
//! share most of their names.

use std::collections::BTreeSet;

use deslop_index::copy_families::some_pair_copied_across_groups;
use tree_sitter::Node;

use super::{
    enclosing_kind, language_cluster_shapes, node_search::KindSearch, parse_for,
    python::python_function_name_starts_with, trimmed_snippet_range, Snippet,
};
use crate::{
    ast::{named_children, ByteRange},
    state::FileId,
};

/// The name prefix pytest collects as a test.
const TEST_PREFIX: &[u8] = b"test_";
/// Stands in for every enum-member access in a masked body.
const ENUM_MASK: &[u8] = b"<enum-member>";

/// One member proved to be a variant of a parametric family in its file.
struct Variant<'src> {
    /// The file the member lives in.
    file_id: FileId,
    /// The names and literals of the member's test body.
    names: BTreeSet<&'src [u8]>,
}

/// Returns true when every member is a variant of a parametric test family
/// in its own file and no two members in different files are copies.
pub(super) fn is_parametric_invariant_test_cluster(snippets: &[Snippet<'_>]) -> bool {
    language_cluster_shapes(snippets, "python", parametric_variant)
        .is_some_and(|variants| !copied_across_files(&variants))
}

/// Proves `snippet` a parametric variant: inside a `test_*` function, naming
/// an enum member in its range, with a sibling test that differs from it
/// only by enum members.
fn parametric_variant<'src>(snippet: &Snippet<'src>) -> Option<Variant<'src>> {
    let tree = parse_for(snippet)?;
    let root = tree.root_node();
    let range = trimmed_snippet_range(snippet).unwrap_or(snippet.range);
    let test = enclosing_kind(root, range, &["function_definition"])?;
    let source = snippet.source;
    let proved = python_function_name_starts_with(test, source, TEST_PREFIX)
        && names_enum_member(root, range, source)
        && has_enum_variant_sibling(root, test, source);
    let body = test.child_by_field_name("body")?;
    proved.then(|| Variant {
        file_id: snippet.file_id,
        names: named_leaves(body, source),
    })
}

/// True when an enum-member access lies in `range`.
fn names_enum_member(root: Node<'_>, range: ByteRange, source: &[u8]) -> bool {
    KindSearch::intersecting(range, |kind| kind == "attribute")
        .with_nested_hits()
        .nodes(root)
        .into_iter()
        .any(|node| is_enum_member_access(node, source))
}

/// True for `Capitalised.UPPER_SNAKE`: a capitalised name, then a member
/// name with an uppercase letter and no lowercase one.
fn is_enum_member_access(node: Node<'_>, source: &[u8]) -> bool {
    let text_of = |field| {
        node.child_by_field_name(field)
            .filter(|child| child.kind() == "identifier")
            .and_then(|child| source.get(child.start_byte()..child.end_byte()))
    };
    node.kind() == "attribute"
        && text_of("object").is_some_and(|name| name.first().is_some_and(u8::is_ascii_uppercase))
        && text_of("attribute").is_some_and(|member| {
            member.iter().any(u8::is_ascii_uppercase) && !member.iter().any(u8::is_ascii_lowercase)
        })
}

/// True when another `test_*` function in the file matches `test` token for
/// token once enum members are masked, while differing in bytes.
fn has_enum_variant_sibling(root: Node<'_>, test: Node<'_>, source: &[u8]) -> bool {
    let whole_file = ByteRange {
        start: root.start_byte(),
        end: root.end_byte(),
    };
    let masked = masked_body(test, source);
    KindSearch::enclosed(whole_file, |kind| kind == "function_definition")
        .with_nested_hits()
        .nodes(root)
        .into_iter()
        .filter(|other| other.id() != test.id())
        .filter(|other| python_function_name_starts_with(*other, source, TEST_PREFIX))
        .any(|other| {
            masked_body(other, source) == masked
                && body_bytes(other, source) != body_bytes(test, source)
        })
}

/// The function body's tokens, every enum-member access replaced by one mask.
fn masked_body<'src>(function: Node<'_>, source: &'src [u8]) -> Option<Vec<&'src [u8]>> {
    let body = function.child_by_field_name("body")?;
    let mut tokens = Vec::new();
    push_masked_tokens(body, source, &mut tokens);
    Some(tokens)
}

/// Appends `node`'s leaf tokens to `tokens`, masking enum-member accesses.
fn push_masked_tokens<'src>(node: Node<'_>, source: &'src [u8], tokens: &mut Vec<&'src [u8]>) {
    if is_enum_member_access(node, source) {
        tokens.push(ENUM_MASK);
        return;
    }
    if node.child_count() == 0 {
        tokens.extend(source.get(node.start_byte()..node.end_byte()));
        return;
    }
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .for_each(|child| push_masked_tokens(child, source, tokens));
}

/// The bytes of a function's body.
fn body_bytes<'src>(function: Node<'_>, source: &'src [u8]) -> Option<&'src [u8]> {
    let body = function.child_by_field_name("body")?;
    source.get(body.start_byte()..body.end_byte())
}

/// The named leaves (names and literals) of `node`.
fn named_leaves<'src>(node: Node<'_>, source: &'src [u8]) -> BTreeSet<&'src [u8]> {
    if node.named_child_count() == 0 {
        return source
            .get(node.start_byte()..node.end_byte())
            .into_iter()
            .collect();
    }
    let children = named_children(node);
    children
        .into_iter()
        .flat_map(|child| named_leaves(child, source))
        .collect()
}

/// True when two members in different files share most of their names: a
/// test family copied into another module, not two families
/// ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT]).
fn copied_across_files(variants: &[Variant<'_>]) -> bool {
    let sets: Vec<&BTreeSet<&[u8]>> = variants.iter().map(|variant| &variant.names).collect();
    let outcome = some_pair_copied_across_groups(&sets, |index| {
        variants.get(index).map(|variant| variant.file_id)
    });
    tracing::debug!(
        variants = variants.len(),
        comparisons = outcome.comparisons,
        matched = outcome.matched,
        "python_parametric copied_across_files"
    );
    outcome.matched
}

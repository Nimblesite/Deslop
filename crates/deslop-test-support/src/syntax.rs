//! Tree-sitter lookups shared by source gates ([TEST-SELECTION],
//! [TEST-SELECTION-SKIP], [CORPUS-PRECISION]).

use tree_sitter::Node;

/// Finds one language's grammar-like entry, or returns its specific curation error.
pub(crate) fn language_entry<'a, T>(
    entries: &'a [(&str, T)],
    language: &str,
    missing: impl FnOnce() -> anyhow::Error,
) -> anyhow::Result<&'a T> {
    entries
        .iter()
        .find(|(id, _)| *id == language)
        .map(|(_, entry)| entry)
        .ok_or_else(missing)
}

/// The first direct named child of `node` with `kind`.
pub(crate) fn child_of_kind<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
    let mut cursor = node.walk();
    let found = node
        .named_children(&mut cursor)
        .find(|child| child.kind() == kind);
    found
}

/// The source slice `node` spans.
pub(crate) fn text(node: Node<'_>, source: &str) -> String {
    source.get(node.byte_range()).unwrap_or_default().to_owned()
}

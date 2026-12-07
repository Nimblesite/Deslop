//! Runs of data rows ([CLONE-NOISE-DATA-ROWS]).
//!
//! A table repeats one row shape with different values in every row, so a
//! window of rows normalises to the same subtree as any other window of the
//! same table, or of an unrelated one. Nothing can be extracted from two
//! windows that share only the shape of a row. A copied table still surfaces
//! through the verbatim escape hatch ([CLONE-NOISE-VERBATIM-SUBGROUP]), and a
//! row holding logic is never a data row, so this filter fails open. A call's
//! arguments and a record's fields are not rows: they say what one thing is.

use std::collections::BTreeSet;

use deslop_index::copy_families::{
    edited_copy_families_indexed, sets_are_copies_indexed, some_pair_copied_indexed,
    MIN_FAMILY_ROWS,
};
use tree_sitter::Node;

/// Fewest sibling rows that form a data-row run.
const MIN_RUN_ROWS: usize = 2;

use super::{
    calls::is_statement_shape, node_intersects_range, node_search::node_enclosed_by_range,
    parse_for, raw_snippet_texts_differ, trimmed_snippet_range, Snippet,
};
use crate::ast::{named_children, named_children_touching, ByteRange};

/// Returns true when every member is a run of data rows, the members are not
/// all the same bytes, and they are not all copies of one another.
pub(super) fn is_data_row_cluster(snippets: &[Snippet<'_>]) -> bool {
    snippets.len() >= MIN_FAMILY_ROWS
        && snippets.iter().all(covers_data_rows)
        && raw_snippet_texts_differ(snippets)
        && !members_are_copies(snippets)
}

/// True when every pair of members holds mostly the same strings: a table
/// copied and then edited, which the exact-bytes escape hatch cannot see.
pub(super) fn members_are_copies(snippets: &[Snippet<'_>]) -> bool {
    let payloads: Vec<BTreeSet<&[u8]>> = snippets.iter().map(member_payloads).collect();
    let outcome = sets_are_copies_indexed(&payloads);
    tracing::debug!(
        members = payloads.len(),
        comparisons = outcome.comparisons,
        matched = outcome.matched,
        "data_rows members_are_copies"
    );
    outcome.matched
}

/// True when some pair of these per-member sets mostly overlaps: the cluster
/// holds one thing copied and edited, whatever else shares it
/// ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT]).
pub(super) fn some_pair_copied(sets: &[BTreeSet<&[u8]>]) -> bool {
    let outcome = some_pair_copied_indexed(sets);
    tracing::debug!(
        members = sets.len(),
        comparisons = outcome.comparisons,
        matched = outcome.matched,
        "data_rows some_pair_copied"
    );
    outcome.matched
}

/// Groups members into families of edited copies, as positions in `snippets`.
/// A family has at least two members. One unrelated member shares a cluster
/// with a copy without being part of it, so the copy is split out, not kept
/// whole ([CLONE-NOISE-DATA-ROWS], [CLONE-NOISE-DATA-ROWS-COPY-SPLIT]).
pub(super) fn edited_copy_families(snippets: &[Snippet<'_>]) -> Vec<Vec<usize>> {
    let payloads: Vec<BTreeSet<&[u8]>> = snippets.iter().map(member_payloads).collect();
    let outcome = edited_copy_families_indexed(&payloads);
    tracing::debug!(
        members = payloads.len(),
        families = outcome.families.len(),
        comparisons = outcome.comparisons,
        "edited copy families split"
    );
    outcome.families
}

/// The string literals inside one member's range: the file's outermost string
/// literals that overlap it, found by binary search in the file's own list
/// ([DECISION-MEMBER-WALK]).
fn member_payloads<'src>(snippet: &Snippet<'src>) -> BTreeSet<&'src [u8]> {
    let Some(tree) = parse_for(snippet) else {
        return BTreeSet::new();
    };
    let strings = snippet.cache.file_strings(snippet.file_id, || {
        let root = tree.root_node();
        let mut spans = Vec::new();
        collect_string_spans(root, node_range(root), &mut spans);
        spans
    });
    let range = snippet.range;
    let first = strings.partition_point(|span| span.end <= range.start);
    strings
        .iter()
        .skip(first)
        .take_while(|span| span.start < range.end)
        .filter_map(|span| snippet.source.get(span.start..span.end))
        .collect()
}

/// The bytes `node` spans.
fn node_range(node: Node<'_>) -> ByteRange {
    ByteRange {
        start: node.start_byte(),
        end: node.end_byte(),
    }
}

/// True when the snippet covers whole, different sibling rows of one shape,
/// none holding logic, that hold a string. Memoised per member range
/// ([DECISION-MEMBER-WALK]).
fn covers_data_rows(snippet: &Snippet<'_>) -> bool {
    snippet.cache.data_row_cover(snippet, || {
        let Some(tree) = parse_for(snippet) else {
            return false;
        };
        let range = trimmed_snippet_range(snippet).unwrap_or(snippet.range);
        let end_inclusive = range.end.saturating_sub(1).max(range.start);
        tree.root_node()
            .descendant_for_byte_range(range.start, end_inclusive)
            .is_some_and(|parent| is_data_row_run(parent, range, snippet.source))
    })
}

/// True when `parent`'s children in `range` are data rows, or `parent` is a
/// wrapper around a node whose are: a whole table is a declaration around its
/// rows. The search stops at logic, so a function is never read as its body.
fn is_data_row_run(parent: Node<'_>, range: ByteRange, source: &[u8]) -> bool {
    if parent.kind().contains("argument") {
        return false;
    }
    let rows: Vec<Node<'_>> = named_children_touching(parent, range)
        .into_iter()
        .filter(|child| !is_trivia(*child))
        .map(unwrap_row)
        .collect();
    let is_run = rows.len() >= MIN_RUN_ROWS
        && rows.iter().all(|row| node_enclosed_by_range(*row, range))
        && !rows
            .iter()
            .any(|row| is_record_field(*row) || row_holds_logic(*row))
        && one_row_shape(&rows, source)
        && rows_differ(&rows, source)
        && holds_a_string(&rows);
    is_run
        || (!is_logic_kind(parent.kind())
            && largest_child(&rows).is_some_and(|child| is_data_row_run(child, range, source)))
}

/// The row spanning the most bytes.
fn largest_child<'tree>(rows: &[Node<'tree>]) -> Option<Node<'tree>> {
    rows.iter()
        .copied()
        .max_by_key(|row| row.end_byte().saturating_sub(row.start_byte()))
}

/// True for what a run may hold beside its rows: comments, and a closing
/// `return` of plain names, which says nothing about the rows above it.
fn is_trivia(node: Node<'_>) -> bool {
    node.kind().contains("comment") || (node.kind() == "return_statement" && returns_names(node))
}

/// True when a subtree holds only names and `nil`-like leaves.
fn returns_names(node: Node<'_>) -> bool {
    named_children(node).into_iter().all(|child| {
        child.kind() == "identifier"
            || child.kind() == "nil"
            || (child.kind() == "expression_list" && returns_names(child))
    })
}

/// Strips single-child wrappers such as an expression statement.
fn unwrap_row(node: Node<'_>) -> Node<'_> {
    match named_children(node).as_slice() {
        [only] if is_statement_shape(node.kind()) => unwrap_row(*only),
        _ => node,
    }
}

/// True when every row has the same kind, width and leading name.
fn one_row_shape(rows: &[Node<'_>], source: &[u8]) -> bool {
    let shapes: BTreeSet<_> = rows.iter().map(|row| row_shape(*row, source)).collect();
    shapes.len() == 1
}

/// A row's kind, its cell count, and the name a call or attribute row leads with.
fn row_shape<'src>(row: Node<'_>, source: &'src [u8]) -> (String, usize, &'src [u8]) {
    let cells = named_children(row);
    let head = cells
        .first()
        .filter(|cell| is_name(**cell))
        .and_then(|cell| source.get(cell.start_byte()..cell.end_byte()))
        .unwrap_or_default();
    (row.kind().to_owned(), cells.len(), head)
}

/// True for a node that names a callee: an identifier or a member path.
fn is_name(node: Node<'_>) -> bool {
    let kind = node.kind();
    kind.contains("identifier") || kind == "selector_expression" || kind == "member_expression"
}

/// True for a named field: fields of one record are not rows of a table.
fn is_record_field(row: Node<'_>) -> bool {
    let kind = row.kind();
    kind.contains("keyed") || kind.contains("pair") || kind.contains("field")
}

/// True when a row is itself computed or holds a cell that is. The row's own
/// statement wrapper is not logic: a Dart `expect(...)` row keeps one.
fn row_holds_logic(row: Node<'_>) -> bool {
    is_logic_kind(row.kind()) || named_children(row).into_iter().any(holds_logic)
}

/// True when a row's subtree computes or branches instead of holding values.
fn holds_logic(node: Node<'_>) -> bool {
    is_statement_shape(node.kind())
        || is_logic_kind(node.kind())
        || named_children(node).into_iter().any(holds_logic)
}

/// Functions, methods, blocks and computed expressions, in every grammar.
fn is_logic_kind(kind: &str) -> bool {
    kind.contains("function")
        || kind.contains("method")
        || kind.contains("constructor")
        || kind.contains("lambda")
        || kind.contains("closure")
        || kind.contains("block")
        || kind.contains("binary")
        || kind.contains("conditional")
        || kind.contains("ternary")
        || kind.contains("assignment")
        || kind == "func_literal"
}

/// True when no two rows are the same bytes: a repeated row is a paste.
fn rows_differ(rows: &[Node<'_>], source: &[u8]) -> bool {
    let texts: BTreeSet<_> = rows
        .iter()
        .filter_map(|row| source.get(row.start_byte()..row.end_byte()))
        .collect();
    texts.len() == rows.len()
}

/// True when the rows hold a string, the payload that makes them data.
fn holds_a_string(rows: &[Node<'_>]) -> bool {
    let mut spans = Vec::new();
    for row in rows {
        collect_string_spans(*row, node_range(*row), &mut spans);
    }
    !spans.is_empty()
}

/// Gathers the outermost string literals of `node` that overlap `range`, as
/// byte spans in source order. Only the children that touch `range` are
/// visited, so a member of a wide table is not charged for every row.
fn collect_string_spans(node: Node<'_>, range: ByteRange, out: &mut Vec<ByteRange>) {
    if !node_intersects_range(node, range) {
        return;
    }
    if is_string_literal(node.kind()) {
        out.push(node_range(node));
        return;
    }
    for child in named_children_touching(node, range) {
        collect_string_spans(child, range, out);
    }
}

/// String literal kinds across the grammars.
fn is_string_literal(kind: &str) -> bool {
    kind.ends_with("string") || kind.ends_with("string_literal") || kind == "template_string"
}

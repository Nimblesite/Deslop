//! Bash-specific cluster filters.
//!
//! Suppresses [CLONE-NOISE-BASH-CASE-DISPATCH]: runs of `case_item` arms
//! inside a `case_statement` that map distinct patterns to single plain
//! literal variable assignments (with an optional differing `*` fallback).

use std::collections::BTreeSet;

use tree_sitter::Node;

use super::{
    helpers::{node_bytes, parse_member},
    language_cluster_shapes,
    node_search::KindSearch,
    raw_snippet_texts_differ, Snippet,
};
use crate::ast::named_children;

/// The language this filter reads.
const LANGUAGE: &str = "bash";
/// Minimum non-wildcard literal-assignment arms per member.
const MIN_DISPATCH_ARMS: usize = 2;
/// Plain literal value kinds accepted on the right of `VAR=...`.
const PLAIN_VALUE_KINDS: [&str; 4] = ["word", "number", "raw_string", "ansi_c_string"];

/// Summary of one Bash `case` dispatch table member.
struct CaseDispatch {
    /// Non-wildcard arm pattern byte strings in source order.
    patterns: Vec<Vec<u8>>,
    /// Raw bytes of any wildcard `*)` arm bodies in this member.
    wildcard_bodies: Vec<Vec<u8>>,
}

/// Detects [CLONE-NOISE-BASH-CASE-DISPATCH]: clusters whose every member is a
/// Bash `case` lookup table mapping pairwise-distinct non-wildcard patterns
/// to single plain-literal `variable_assignment`s (plus optional differing
/// wildcard `*)` fallback arms). Copied tables with repeated keys, verbatim
/// copies, or multi-statement/command arms stay reported.
pub(super) fn is_bash_case_dispatch_cluster(snippets: &[Snippet<'_>]) -> bool {
    language_cluster_shapes(snippets, LANGUAGE, case_dispatch_shape).is_some_and(|tables| {
        non_wildcard_patterns_distinct(&tables)
            && wildcard_bodies_differ(&tables)
            && raw_snippet_texts_differ(snippets)
    })
}

/// Extracts [`CaseDispatch`] when `snippet` lies wholly within one
/// `case_statement` and covers a run of pure literal-assignment arms.
fn case_dispatch_shape(snippet: &Snippet<'_>) -> Option<CaseDispatch> {
    let (tree, range) = parse_member(snippet)?;
    let arms = KindSearch::intersecting(range, |kind| kind == "case_item").nodes(tree.root_node());
    let parent = arms.first()?.parent()?;
    let enclosed_in_case = parent.kind() == "case_statement"
        && parent.start_byte() <= range.start
        && range.end <= parent.end_byte()
        && arms.iter().all(|arm| arm.parent() == Some(parent));
    if !enclosed_in_case {
        return None;
    }
    collect_dispatch_arms(&arms, snippet.source)
}

/// Validates every `case_item` in `arms` and splits non-wildcard patterns
/// from optional wildcard fallback bodies.
fn collect_dispatch_arms(arms: &[Node<'_>], source: &[u8]) -> Option<CaseDispatch> {
    let mut dispatch = CaseDispatch {
        patterns: Vec::new(),
        wildcard_bodies: Vec::new(),
    };
    for &arm in arms {
        record_dispatch_arm(arm, source, &mut dispatch)?;
    }
    (dispatch.patterns.len() >= MIN_DISPATCH_ARMS).then_some(dispatch)
}

/// Classifies one `case_item` as either a wildcard fallback or a single
/// plain-literal assignment arm, appending its bytes to `out`.
fn record_dispatch_arm(arm: Node<'_>, source: &[u8], out: &mut CaseDispatch) -> Option<()> {
    if arm.child_by_field_name("fallthrough").is_some() {
        return None;
    }
    let values = arm_pattern_nodes(arm);
    if is_wildcard_arm(&values, source) {
        out.wildcard_bodies.push(wildcard_body_bytes(arm, source)?);
        return Some(());
    }
    is_single_literal_assignment_body(arm, source).then_some(())?;
    out.patterns.extend(pattern_bytes(&values, source)?);
    Some(())
}

/// All `value` pattern nodes of one `case_item`.
fn arm_pattern_nodes(arm: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = arm.walk();
    let patterns = arm.children_by_field_name("value", &mut cursor).collect();
    patterns
}

/// True when `values` is the single catch-all `*` pattern.
fn is_wildcard_arm(values: &[Node<'_>], source: &[u8]) -> bool {
    matches!(values, [only] if node_bytes(*only, source) == Some(b"*"))
}

/// Collects raw bytes for every pattern in `values`.
fn pattern_bytes(values: &[Node<'_>], source: &[u8]) -> Option<Vec<Vec<u8>>> {
    if values.is_empty() {
        return None;
    }
    values
        .iter()
        .map(|node| node_bytes(*node, source).map(<[u8]>::to_vec))
        .collect()
}

/// Body statements of `arm`, excluding pattern `value`s and comments.
fn arm_body_statements(arm: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = arm.walk();
    let pattern_starts: BTreeSet<usize> = arm
        .children_by_field_name("value", &mut cursor)
        .map(|node| node.start_byte())
        .collect();
    named_children(arm)
        .into_iter()
        .filter(|child| child.kind() != "comment" && !pattern_starts.contains(&child.start_byte()))
        .collect()
}

/// Raw body bytes of a wildcard arm, joined across its statements.
fn wildcard_body_bytes(arm: Node<'_>, source: &[u8]) -> Option<Vec<u8>> {
    let statements = arm_body_statements(arm);
    let first = statements.first()?;
    let last = statements.last()?;
    source
        .get(first.start_byte()..last.end_byte())
        .map(<[u8]>::to_vec)
}

/// True when `arm`'s body is exactly one plain `VAR=<literal>` assignment.
fn is_single_literal_assignment_body(arm: Node<'_>, source: &[u8]) -> bool {
    let statements = arm_body_statements(arm);
    matches!(statements.as_slice(), [only] if is_plain_literal_assignment(*only, source))
}

/// True for `NAME=<plain literal>` using `=` (not `+=`) with no expansion.
fn is_plain_literal_assignment(node: Node<'_>, source: &[u8]) -> bool {
    if node.kind() != "variable_assignment" {
        return false;
    }
    let has_plain_name = node
        .child_by_field_name("name")
        .is_some_and(|name| name.kind() == "variable_name");
    let has_plain_value = node
        .child_by_field_name("value")
        .is_some_and(is_plain_bash_literal);
    has_plain_name && has_plain_value && assignment_uses_equals(node, source)
}

/// True when the anonymous operator token of `assignment` is `=`.
fn assignment_uses_equals(assignment: Node<'_>, source: &[u8]) -> bool {
    let mut cursor = assignment.walk();
    let equals = assignment
        .children(&mut cursor)
        .any(|child| !child.is_named() && node_bytes(child, source) == Some(b"="));
    equals
}

/// True for a Bash literal carrying no variable expansion or command substitution.
fn is_plain_bash_literal(node: Node<'_>) -> bool {
    if PLAIN_VALUE_KINDS.contains(&node.kind()) {
        return true;
    }
    node.kind() == "string"
        && named_children(node)
            .into_iter()
            .all(|child| child.kind() == "string_content")
}

/// True when every non-wildcard pattern across all members is unique.
fn non_wildcard_patterns_distinct(tables: &[CaseDispatch]) -> bool {
    let all: Vec<&[u8]> = tables
        .iter()
        .flat_map(|table| table.patterns.iter().map(Vec::as_slice))
        .collect();
    all.len() >= MIN_DISPATCH_ARMS
        && all.iter().copied().collect::<BTreeSet<&[u8]>>().len() == all.len()
}

/// True unless two or more members share identical wildcard fallback bodies.
fn wildcard_bodies_differ(tables: &[CaseDispatch]) -> bool {
    let wildcards: Vec<&[Vec<u8>]> = tables
        .iter()
        .filter(|table| !table.wildcard_bodies.is_empty())
        .map(|table| table.wildcard_bodies.as_slice())
        .collect();
    let Some(first) = wildcards.first() else {
        return true;
    };
    wildcards.len() < 2 || wildcards.iter().any(|body| body != first)
}

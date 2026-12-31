//! Value-class accessor scaffolding shared by PHP and Java
//! ([CLONE-NOISE-PHP-ACCESSORS], [LANG-CAND-JAVA]).
//!
//! Fields/properties, constructors that only store their parameters (and
//! forward to `parent::__construct` / `super`), and getters/setters that
//! only read or write a field all normalise to one shape in every value
//! class. They carry no logic to extract, so a run of nothing else is not
//! a clone. Any statement outside these forms fails the proof and the
//! cluster stays; byte-identical copies keep the verbatim escape hatch.

use tree_sitter::Node;

use super::{
    enclosing_kind, node_intersects_range, parse_for, raw_snippet_texts_differ,
    trimmed_snippet_range, Snippet,
};
use crate::ast::{named_children, ByteRange};

/// Grammar-specific node kinds for one value-class language.
struct AccessorDialect {
    /// Body node holding a class's members.
    class_body: &'static [&'static str],
    /// Comment kinds ignored inside the class and method bodies.
    comments: &'static [&'static str],
    /// Class field/property declaration kind.
    field_kind: &'static str,
    /// Method and constructor declaration kinds.
    method_kinds: &'static [&'static str],
    /// Java uses `field_access` / `this` / `identifier`; PHP uses `$this->x` / `variable_name`.
    is_java: bool,
}

/// PHP value-class dialect.
const PHP_DIALECT: AccessorDialect = AccessorDialect {
    class_body: &["declaration_list"],
    comments: &["comment"],
    field_kind: "property_declaration",
    method_kinds: &["method_declaration"],
    is_java: false,
};

/// Java value-class dialect.
const JAVA_DIALECT: AccessorDialect = AccessorDialect {
    class_body: &["class_body"],
    comments: &["line_comment", "block_comment"],
    field_kind: "field_declaration",
    method_kinds: &["method_declaration", "constructor_declaration"],
    is_java: true,
};

/// Selects the accessor dialect for `language`, or `None` when unsupported.
const fn dialect_for(language: &str) -> Option<&'static AccessorDialect> {
    match language.as_bytes() {
        b"php" => Some(&PHP_DIALECT),
        b"java" => Some(&JAVA_DIALECT),
        _ => None,
    }
}

/// Returns true when every member covers only value-class scaffolding.
pub(super) fn is_accessor_scaffold_cluster(snippets: &[Snippet<'_>]) -> bool {
    let Some(language) = snippets.first().map(|snippet| snippet.language) else {
        return false;
    };
    let Some(dialect) = dialect_for(language) else {
        return false;
    };
    snippets.len() >= 2
        && snippets.iter().all(|snippet| snippet.language == language)
        && raw_snippet_texts_differ(snippets)
        && snippets
            .iter()
            .all(|snippet| covers_scaffold(snippet, dialect))
}

/// True when the class members the snippet touches are all scaffolding.
fn covers_scaffold(snippet: &Snippet<'_>, dialect: &AccessorDialect) -> bool {
    let Some(tree) = parse_for(snippet) else {
        return false;
    };
    let range = trimmed_snippet_range(snippet).unwrap_or(snippet.range);
    let Some(body) = enclosing_kind(tree.root_node(), range, dialect.class_body)
        .or_else(|| sole_class_body(tree.root_node(), range))
    else {
        return false;
    };
    let members: Vec<Node<'_>> = named_children(body)
        .into_iter()
        .filter(|member| {
            node_intersects_range(*member, range) && !dialect.comments.contains(&member.kind())
        })
        .collect();
    !members.is_empty()
        && members
            .iter()
            .all(|member| is_scaffold_member(*member, snippet.source, dialect))
}

/// The body of the one class a whole-file member holds.
fn sole_class_body(root: Node<'_>, range: ByteRange) -> Option<Node<'_>> {
    let classes: Vec<Node<'_>> = named_children(root)
        .into_iter()
        .filter(|node| node_intersects_range(*node, range) && node.kind() == "class_declaration")
        .collect();
    match classes.as_slice() {
        [only] => only.child_by_field_name("body"),
        _ => None,
    }
}

/// A field/property, or a method/constructor made only of stored parameters
/// and returned fields.
fn is_scaffold_member(member: Node<'_>, source: &[u8], dialect: &AccessorDialect) -> bool {
    if member.kind() == dialect.field_kind {
        return !dialect.is_java || !subtree_has_logic(member);
    }
    if dialect.method_kinds.contains(&member.kind()) {
        return member.child_by_field_name("body").is_some_and(|body| {
            named_children(body)
                .into_iter()
                .filter(|statement| !dialect.comments.contains(&statement.kind()))
                .all(|statement| is_scaffold_statement(statement, source, dialect))
        });
    }
    false
}

/// True when a Java field initialiser holds a call, allocation or lambda.
fn subtree_has_logic(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "method_invocation" | "object_creation_expression" | "lambda_expression"
    ) || named_children(node).into_iter().any(subtree_has_logic)
}

/// A getter return, setter/constructor field store, or super/parent forward.
fn is_scaffold_statement(statement: Node<'_>, source: &[u8], dialect: &AccessorDialect) -> bool {
    let inner = named_children(statement);
    match (statement.kind(), inner.as_slice()) {
        ("return_statement", [value]) => is_own_field(*value, source, dialect),
        ("explicit_constructor_invocation", _) if dialect.is_java => {
            passes_only_java_identifiers(statement)
        }
        ("expression_statement", [expression]) => match expression.kind() {
            "assignment_expression" => stores_parameter(*expression, source, dialect),
            "scoped_call_expression" if !dialect.is_java => passes_only_php_variables(*expression),
            _ => false,
        },
        _ => false,
    }
}

/// True for `$this->name` (PHP) or `this.name` / bare `name` (Java).
fn is_own_field(node: Node<'_>, source: &[u8], dialect: &AccessorDialect) -> bool {
    if dialect.is_java {
        return node.kind() == "identifier"
            || (node.kind() == "field_access"
                && node
                    .child_by_field_name("object")
                    .is_some_and(|object| object.kind() == "this"));
    }
    node.kind() == "member_access_expression"
        && node
            .child_by_field_name("object")
            .and_then(|object| source.get(object.start_byte()..object.end_byte()))
            .is_some_and(|object| object == b"$this")
}

/// True for `$this->name = $param` (PHP) or `this.name = param` / `name = param` (Java).
fn stores_parameter(assignment: Node<'_>, source: &[u8], dialect: &AccessorDialect) -> bool {
    let param_kind = if dialect.is_java {
        "identifier"
    } else {
        "variable_name"
    };
    assignment
        .child_by_field_name("left")
        .is_some_and(|left| is_own_field(left, source, dialect))
        && assignment
            .child_by_field_name("right")
            .is_some_and(|right| right.kind() == param_kind)
}

/// True when a PHP `parent::__construct(...)` call passes only plain variables.
fn passes_only_php_variables(call: Node<'_>) -> bool {
    call.child_by_field_name("arguments").is_some_and(|arguments| {
        named_children(arguments).into_iter().all(|argument| {
            matches!(named_children(argument).as_slice(), [value] if value.kind() == "variable_name")
        })
    })
}

/// True when a Java `super(...)` / `this(...)` call passes only plain identifiers.
fn passes_only_java_identifiers(invocation: Node<'_>) -> bool {
    invocation
        .child_by_field_name("arguments")
        .is_some_and(|arguments| {
            named_children(arguments)
                .into_iter()
                .all(|argument| argument.kind() == "identifier")
        })
}

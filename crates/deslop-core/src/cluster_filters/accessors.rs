//! Value-class accessor scaffolding shared by PHP and Java
//! ([CLONE-NOISE-PHP-ACCESSORS], [LANG-CAND-JAVA]).
//!
//! Fields/properties, constructors that only store their parameters (and
//! forward to `parent::__construct` / `super`), and getters/setters that
//! only read or write a field all normalise to one shape in every value
//! class. They carry no logic to extract, so a run of nothing else is not
//! a clone. Any statement or computed field initialiser outside these forms
//! fails the proof and the cluster stays; byte-identical copies keep the
//! verbatim escape hatch.

use std::collections::HashSet;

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
    /// Java uses `field_access` / `this` / declared fields; PHP uses `$this->x` / `variable_name`.
    is_java: bool,
}

/// Plain Java literal kinds allowed as uncomputed field initialisers.
const PLAIN_JAVA_LITERALS: &[&str] = &[
    "decimal_integer_literal",
    "hex_integer_literal",
    "octal_integer_literal",
    "binary_integer_literal",
    "decimal_floating_point_literal",
    "hex_floating_point_literal",
    "character_literal",
    "string_literal",
    "true",
    "false",
    "null_literal",
];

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

/// Per-member Java scope used to distinguish real class fields from parameters.
struct JavaScope<'a> {
    /// Names declared by `field_declaration` on the enclosing class.
    fields: &'a HashSet<&'a [u8]>,
    /// Names bound by `formal_parameters` on the current method or constructor.
    params: HashSet<&'a [u8]>,
}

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
    let fields = declared_java_fields(body, snippet.source, dialect);
    let members: Vec<Node<'_>> = named_children(body)
        .into_iter()
        .filter(|member| {
            node_intersects_range(*member, range) && !dialect.comments.contains(&member.kind())
        })
        .collect();
    !members.is_empty()
        && members
            .iter()
            .all(|member| is_scaffold_member(*member, snippet.source, dialect, &fields))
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

/// Collects every field identifier declared in a Java `class_body`.
fn declared_java_fields<'a>(
    body: Node<'_>,
    source: &'a [u8],
    dialect: &AccessorDialect,
) -> HashSet<&'a [u8]> {
    if !dialect.is_java {
        return HashSet::new();
    }
    named_children(body)
        .into_iter()
        .filter(|member| member.kind() == dialect.field_kind)
        .flat_map(named_children)
        .filter(|child| child.kind() == "variable_declarator")
        .filter_map(|decl| decl.child_by_field_name("name"))
        .filter_map(|name| source.get(name.byte_range()))
        .collect()
}

/// Collects every parameter identifier bound by a Java method or constructor.
fn java_param_names<'a>(member: Node<'_>, source: &'a [u8]) -> HashSet<&'a [u8]> {
    member
        .child_by_field_name("parameters")
        .into_iter()
        .flat_map(named_children)
        .filter_map(|param| param.child_by_field_name("name"))
        .filter_map(|name| source.get(name.byte_range()))
        .collect()
}

/// A field/property, or a method/constructor made only of stored parameters
/// and returned fields.
fn is_scaffold_member<'a>(
    member: Node<'_>,
    source: &'a [u8],
    dialect: &AccessorDialect,
    fields: &'a HashSet<&'a [u8]>,
) -> bool {
    if member.kind() == dialect.field_kind {
        return !dialect.is_java || has_only_plain_java_initialisers(member);
    }
    if dialect.method_kinds.contains(&member.kind()) {
        let scope = JavaScope {
            fields,
            params: if dialect.is_java {
                java_param_names(member, source)
            } else {
                HashSet::new()
            },
        };
        return member.child_by_field_name("body").is_some_and(|body| {
            named_children(body)
                .into_iter()
                .filter(|statement| !dialect.comments.contains(&statement.kind()))
                .all(|statement| is_scaffold_statement(statement, source, dialect, &scope))
        });
    }
    false
}

/// True when every `variable_declarator` in a Java field has no initialiser
/// or only a plain literal (no arithmetic, ternary, call, allocation or lambda).
fn has_only_plain_java_initialisers(field: Node<'_>) -> bool {
    named_children(field)
        .into_iter()
        .filter(|child| child.kind() == "variable_declarator")
        .all(|decl| {
            decl.child_by_field_name("value")
                .is_none_or(|value| PLAIN_JAVA_LITERALS.contains(&value.kind()))
        })
}

/// A getter return, setter/constructor field store, or super/parent forward.
fn is_scaffold_statement(
    statement: Node<'_>,
    source: &[u8],
    dialect: &AccessorDialect,
    scope: &JavaScope<'_>,
) -> bool {
    let inner = named_children(statement);
    match (statement.kind(), inner.as_slice()) {
        ("return_statement", [value]) => is_own_field(*value, source, dialect, scope),
        ("explicit_constructor_invocation", _) if dialect.is_java => {
            passes_only_java_params(statement, source, scope)
        }
        ("expression_statement", [expression]) => match expression.kind() {
            "assignment_expression" if dialect.is_java => {
                stores_java_parameter(*expression, source, dialect, scope)
            }
            "assignment_expression" => stores_php_variable(*expression, source, dialect, scope),
            "scoped_call_expression" if !dialect.is_java => passes_only_php_variables(*expression),
            _ => false,
        },
        _ => false,
    }
}

/// True for `$this->name` (PHP), or `this.name` / an unshadowed declared
/// field `name` (Java). Bare parameters or locals are never own fields.
fn is_own_field(
    node: Node<'_>,
    source: &[u8],
    dialect: &AccessorDialect,
    scope: &JavaScope<'_>,
) -> bool {
    if dialect.is_java {
        return match node.kind() {
            "field_access" => node
                .child_by_field_name("object")
                .is_some_and(|object| object.kind() == "this"),
            "identifier" => source
                .get(node.byte_range())
                .is_some_and(|name| scope.fields.contains(name) && !scope.params.contains(name)),
            _ => false,
        };
    }
    node.kind() == "member_access_expression"
        && node
            .child_by_field_name("object")
            .and_then(|object| source.get(object.byte_range()))
            .is_some_and(|object| object == b"$this")
}

/// True for `$this->name = $param` (PHP), whose grammar gives a compound
/// assignment a kind of its own.
fn stores_php_variable(
    assignment: Node<'_>,
    source: &[u8],
    dialect: &AccessorDialect,
    scope: &JavaScope<'_>,
) -> bool {
    field_matches(assignment, "left", |left| {
        is_own_field(left, source, dialect, scope)
    }) && field_matches(assignment, "right", |right| right.kind() == "variable_name")
}

/// True for `this.name = param` / `name = param` (Java). Every Java
/// assignment is one grammar kind, so the operator has to be read: `+=` and
/// its siblings compute a value and are logic, never a store.
fn stores_java_parameter(
    assignment: Node<'_>,
    source: &[u8],
    dialect: &AccessorDialect,
    scope: &JavaScope<'_>,
) -> bool {
    field_matches(assignment, "operator", |operator| operator.kind() == "=")
        && field_matches(assignment, "left", |left| {
            is_own_field(left, source, dialect, scope)
        })
        && field_matches(assignment, "right", |right| {
            is_java_param(right, source, scope)
        })
}

/// True when `node` has a child in `field` and `accepts` holds for it.
fn field_matches(node: Node<'_>, field: &str, accepts: impl FnOnce(Node<'_>) -> bool) -> bool {
    node.child_by_field_name(field).is_some_and(accepts)
}

/// True when `node` names a parameter of the current Java method.
fn is_java_param(node: Node<'_>, source: &[u8], scope: &JavaScope<'_>) -> bool {
    node.kind() == "identifier"
        && source
            .get(node.byte_range())
            .is_some_and(|name| scope.params.contains(name))
}

/// True when a PHP `parent::__construct(...)` call passes only plain variables.
fn passes_only_php_variables(call: Node<'_>) -> bool {
    call.child_by_field_name("arguments").is_some_and(|arguments| {
        named_children(arguments).into_iter().all(|argument| {
            matches!(named_children(argument).as_slice(), [value] if value.kind() == "variable_name")
        })
    })
}

/// True when a Java `super(...)` / `this(...)` call passes only bound parameters.
fn passes_only_java_params(invocation: Node<'_>, source: &[u8], scope: &JavaScope<'_>) -> bool {
    invocation
        .child_by_field_name("arguments")
        .is_some_and(|arguments| {
            named_children(arguments)
                .into_iter()
                .all(|argument| is_java_param(argument, source, scope))
        })
}

//! C and C++ language plugins: one kind table, two grammars.
//!
//! Implements [PIPELINE-LANG-TRAIT] for C (`tree-sitter-c`, [LANG-CAND-C])
//! and C++ (`tree-sitter-cpp`, [LANG-CAND-CPP]). The C++ grammar is the C
//! grammar plus its own productions, and a grammar never emits a kind it
//! does not have, so both specs read the same three tables: a C++-only row
//! is inert under C and the C tree is exactly what it was before C++
//! existed. Normalisation follows the Type-2-invariance principle
//! ([CLONE-TYPE-TAXONOMY]):
//!
//! - Identifier leaves — `identifier`, `field_identifier`,
//!   `type_identifier`, `statement_identifier` (goto labels),
//!   `primitive_type`, `sized_type_specifier` (`unsigned long`, `short int`),
//!   and C++'s `namespace_identifier`, `operator_name`
//!   and `auto` — collapse to `"__ident__"`, so a renamed function, struct
//!   member, typedef, label or namespace, or an `int` swapped for a
//!   `double`, fingerprints identically (parity with C#'s
//!   `predefined_type` and Rust's `primitive_type`). `operator==` and
//!   `operator<` are names, told apart by content like any two names.
//! - Constant leaves collapse to `"__literal__"`: `number_literal`,
//!   `character`, `string_content`, `escape_sequence`, `system_lib_string`,
//!   the `true` / `false` / `null` value leaves (`nullptr` is `null`), and
//!   C++'s `raw_string_content`, `raw_string_delimiter` and
//!   `literal_suffix`. The `string_literal`, `char_literal`,
//!   `concatenated_string`, `raw_string_literal` and `user_defined_literal`
//!   wrappers stay structural so adjacent-string concatenation keeps a
//!   shape distinct from one literal.
//! - `comment` is dropped as trivia.
//! - Everything else, including every preprocessor node, templates,
//!   qualified names and lambdas, passes through unchanged. `#include` and
//!   `#define` are then kept out of clone evidence by the boilerplate
//!   filter ([LANG-CAND-C-PREPROC]) because the grammar never parses a
//!   macro body.
//!
//! Shared walking / interning plumbing lives in [`super::shared`].

use std::iter::successors;

use tree_sitter::{Language, Node};

use crate::{
    ast::named_children,
    lang::{shared::parse_source, LanguageSpec, SpecParser},
};

/// Trivia both grammars drop.
const COMMENT_KINDS: &[&str] = &["comment"];

/// Identifier leaves of `tree-sitter-c` 0.24.x, then the three only
/// `tree-sitter-cpp` adds ([LANG-CAND-CPP]).
const IDENTIFIER_KINDS: &[&str] = &[
    "identifier",
    "field_identifier",
    "type_identifier",
    "statement_identifier",
    "primitive_type",
    SIZED_TYPE_KIND,
    "namespace_identifier",
    "operator_name",
    "auto",
];

/// Constant leaves of `tree-sitter-c` 0.24.x, then the three only
/// `tree-sitter-cpp` adds ([LANG-CAND-CPP]).
const LITERAL_KINDS: &[&str] = &[
    "number_literal",
    "character",
    "string_content",
    "escape_sequence",
    "system_lib_string",
    "true",
    "false",
    "null",
    "raw_string_content",
    "raw_string_delimiter",
    "literal_suffix",
];

/// The spec both languages share, differing only in identity, extensions
/// and grammar ([PIPELINE-LANG-TRAIT]).
const fn family_spec(
    id: &'static str,
    file_extensions: &'static [&'static str],
    grammar: fn() -> Language,
) -> LanguageSpec {
    LanguageSpec {
        id,
        file_extensions,
        grammar,
        comment_kinds: COMMENT_KINDS,
        identifier_kinds: IDENTIFIER_KINDS,
        literal_kinds: LITERAL_KINDS,
        prologue_kinds: &[],
        refactor: None,
    }
}

/// [LANG-CAND-C] C: `.c` and `.h`.
static SPEC: LanguageSpec = family_spec("c", &["c", "h"], || tree_sitter_c::LANGUAGE.into());

/// [LANG-CAND-CPP] C++: sources, headers, template implementation files
/// and module interface units.
static CPP_SPEC: LanguageSpec = family_spec(
    "cpp",
    &[
        "cpp", "cc", "cxx", "hpp", "hh", "hxx", "ipp", "tpp", "ixx", "cppm",
    ],
    || tree_sitter_cpp::LANGUAGE.into(),
);

/// The type C spells in several words: `unsigned long`, `short int`.
const SIZED_TYPE_KIND: &str = "sized_type_specifier";

/// [LANG-CAND-C] Whether the raw `kind` is one type name whatever the
/// grammar nests in it: `long int` holds a `primitive_type`, `long` holds
/// nothing, and both are the same leaf `int` is.
pub(super) fn is_whole_type_name(kind: &str) -> bool {
    kind == SIZED_TYPE_KIND
}

/// The kind a C++ object built inside a function body normalises to.
const OBJECT_DECLARATION_KIND: &str = "object_declaration";

/// [LANG-CAND-CPP-PROTOTYPE] The normalised kind of `node`, whose own kind
/// is `kind`. C++ spells `LockGuard guard(mutex);` and a prototype the same
/// way, and only the place tells them apart: inside a function body the
/// declaration runs, so it is evidence and never a prototype.
pub(super) fn contextual_kind(language: &str, node: Node<'_>, kind: &'static str) -> &'static str {
    let built_in_body = language == CPP_SPEC.id
        && kind == "declaration"
        && declares_function(node)
        && successors(node.parent(), Node::parent)
            .any(|outer| outer.kind() == "compound_statement");
    if built_in_body {
        OBJECT_DECLARATION_KIND
    } else {
        kind
    }
}

/// Whether the grammar read one of `node`'s declarators as a function,
/// behind a pointer or a reference included.
fn declares_function(node: Node<'_>) -> bool {
    named_children(node)
        .into_iter()
        .any(|child| match child.kind() {
            "function_declarator" => true,
            "pointer_declarator" | "reference_declarator" => declares_function(child),
            _ => false,
        })
}

/// [LANG-CAND-CPP-MISREAD] Whether the grammar misread part of a C++ file.
/// It never expands a macro, so `class LIB_API Widget : public Base {` leaves
/// broken nodes, and `struct LIB_API Widget {` reads cleanly as a function
/// that has a name and no parameter list, which C++ does not have.
pub(crate) fn is_misread(language: &str, root: Node<'_>) -> bool {
    language == CPP_SPEC.id && (root.has_error() || defines_function_without_parameters(root))
}

/// Whether any function definition below `root` declares a bare name.
fn defines_function_without_parameters(root: Node<'_>) -> bool {
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        let bare_name = node.kind() == "function_definition"
            && node
                .child_by_field_name("declarator")
                .is_some_and(|declarator| declarator.kind() == "identifier");
        if bare_name {
            return true;
        }
        pending.extend(named_children(node));
    }
    false
}

/// The extension both languages write headers in ([LANG-CAND-CPP-HEADER]).
const SHARED_HEADER_EXTENSION: &str = "h";

/// Whether a file the registry gave to `language` by its `extension` could
/// be either language, so its content has to decide
/// ([LANG-CAND-CPP-HEADER]).
#[must_use]
pub fn is_shared_header(language: &str, extension: &str) -> bool {
    language == SPEC.id && extension == SHARED_HEADER_EXTENSION
}

/// [LANG-CAND-CPP-HEADER] The language of a `.h` file, decided by which
/// grammar reads it: C when the C grammar parses it clean, and C++ only
/// when the C++ grammar leaves strictly fewer broken nodes. A tie stays C,
/// so a header neither grammar can read, and every header C already read,
/// keeps the identity it had before C++ was registered.
///
/// Neither grammar is a superset in practice: a class or a template is
/// broken syntax to C, and C that names a variable `class` or `new`, or
/// defines a function K&R style, is broken syntax to C++.
#[must_use]
pub fn header_language(source: &[u8]) -> &'static str {
    let broken_as_c = broken_nodes(&SPEC, source);
    if broken_as_c == 0 || broken_nodes(&CPP_SPEC, source) >= broken_as_c {
        return SPEC.id;
    }
    CPP_SPEC.id
}

/// How many error and missing nodes `spec`'s grammar leaves in `source`; a
/// source the grammar cannot parse at all counts as wholly broken.
fn broken_nodes(spec: &LanguageSpec, source: &[u8]) -> usize {
    parse_source(spec.id, &(spec.grammar)(), source)
        .map_or(usize::MAX, |tree| count_broken(tree.root_node()))
}

/// Error and missing nodes at or below `root`, skipping every subtree the
/// grammar read without one.
fn count_broken(root: Node<'_>) -> usize {
    let mut pending = vec![root];
    let mut broken = 0_usize;
    while let Some(node) = pending.pop() {
        if !node.has_error() && !node.is_missing() {
            continue;
        }
        broken = broken.saturating_add(usize::from(node.is_error() || node.is_missing()));
        let mut cursor = node.walk();
        pending.extend(node.children(&mut cursor));
    }
    broken
}

/// The C implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&SPEC);

/// The C++ implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static CPP_PARSER: SpecParser = SpecParser(&CPP_SPEC);

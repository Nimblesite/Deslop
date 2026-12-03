//! Shared JavaScript / TypeScript normalisation tables.
//!
//! The JavaScript, TypeScript, TSX, and JSX grammars are separate
//! tree-sitter entry points, but their identifier / literal / trivia
//! vocabularies intentionally overlap. This module owns those tables so
//! the language plug-ins differ only by id, extensions, and grammar
//! constant ([LANG-CAND-TYPESCRIPT], [LANG-CAND-JAVASCRIPT],
//! [PIPELINE-LANG-TRAIT]).

/// Trivia nodes emitted by the JS / TS grammars: comments and hash-bang
/// lines.
pub(crate) static COMMENT_KINDS: &[&str] = &["comment", "html_comment", "hash_bang_line"];

/// Identifier-like JS / TS nodes whose spelling should not affect Type-2
/// clone detection. Only leaf identifier kinds collapse, matching the
/// Dart / C# / Python providers: the structural multi-segment nodes
/// `nested_identifier` and `nested_type_identifier` (e.g. `React.FC`,
/// `<Foo.Bar/>`) intentionally stay structural via interning so a qualified
/// name keeps a shape distinct from a bare identifier while its leaf
/// segments still collapse for rename-invariance.
pub(crate) static IDENTIFIER_KINDS: &[&str] = &[
    "identifier",
    "private_property_identifier",
    "property_identifier",
    "shorthand_property_identifier",
    "shorthand_property_identifier_pattern",
    "statement_identifier",
    "type_identifier",
];

/// Literal-like JS / TS nodes collapsed by normalisation. Template
/// substitutions stay structural so the interpolated expression shape is
/// still fingerprinted, while the `regex` wrapper is collapsed together
/// with its `regex_pattern` / `regex_flags` children so a regex is fully
/// value-erased. `jsx_text` and `html_character_reference` are both textual
/// JSX content, so collapsing the entity (the textual sibling of
/// `string_fragment` and `escape_sequence`) stops its node kind from
/// leaking into the clone shape: `<b>&amp;</b>` and `<b>plus</b>` then
/// fingerprint as the same single-literal element instead of an entity node
/// versus a text node.
pub(crate) static LITERAL_KINDS: &[&str] = &[
    "escape_sequence",
    "false",
    "html_character_reference",
    "jsx_text",
    "null",
    "number",
    "regex",
    "regex_flags",
    "regex_pattern",
    "string",
    "string_fragment",
    "template_string",
    "true",
    "undefined",
];

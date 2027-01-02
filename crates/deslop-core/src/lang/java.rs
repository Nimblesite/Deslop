//! Java language plugin.
//!
//! Implements [PIPELINE-LANG-TRAIT] for Java using the `tree-sitter-java`
//! grammar ([LANG-CAND-JAVA]). Normalisation follows the Type-2-invariance
//! principle ([CLONE-TYPE-TAXONOMY]) with the same identifier / literal /
//! trivia collapse the other languages use:
//!
//! - Identifier leaves — `identifier`, `type_identifier`, `integral_type`,
//!   `floating_point_type` and `boolean_type` — collapse to `"__ident__"`,
//!   so renaming variables, methods, classes or swapping `int` for `long`
//!   never hides a clone (parity with C#'s `predefined_type`, Rust's and
//!   C's `primitive_type`). `void_type`, `scoped_identifier` and
//!   `scoped_type_identifier` remain structural so qualified names and
//!   void-returning methods keep their shape.
//! - Constant leaves collapse to `"__literal__"`: decimal/hex/octal/binary
//!   integers, decimal/hex floats, `character_literal`, `string_literal`
//!   together with its `string_fragment`, `multiline_string_fragment` and
//!   `escape_sequence` parts, and `true` / `false` / `null_literal`.
//!   `string_interpolation` inside Java 21 templates stays structural so
//!   interpolated expressions keep their descendants.
//! - `line_comment` and `block_comment` (including Javadoc) drop as trivia.
//! - `package_declaration` and `import_declaration` are classified as
//!   boilerplate ([PIPELINE-BOILERPLATE-FILTER]), and `package_declaration`
//!   is a mandated prologue ([PIPELINE-FINGERPRINT-MERKLE-ROOT]).
//!
//! Shared walking / interning plumbing lives in [`super::shared`].

use crate::lang::{LanguageSpec, SpecParser};

/// What the Java plugin is made of ([PIPELINE-LANG-TRAIT]): the grammar and
/// the identifier / literal / trivia families emitted by `tree-sitter-java`
/// 0.23.x ([LANG-CAND-JAVA]).
static SPEC: LanguageSpec = LanguageSpec {
    id: "java",
    file_extensions: &["java"],
    grammar: || tree_sitter_java::LANGUAGE.into(),
    comment_kinds: &["line_comment", "block_comment"],
    identifier_kinds: &[
        "identifier",
        "type_identifier",
        "integral_type",
        "floating_point_type",
        "boolean_type",
    ],
    literal_kinds: &[
        "decimal_integer_literal",
        "hex_integer_literal",
        "octal_integer_literal",
        "binary_integer_literal",
        "decimal_floating_point_literal",
        "hex_floating_point_literal",
        "character_literal",
        "string_literal",
        "string_fragment",
        "multiline_string_fragment",
        "escape_sequence",
        "true",
        "false",
        "null_literal",
    ],
    prologue_kinds: &[],
    refactor: None,
};

/// The Java implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&SPEC);

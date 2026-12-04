//! Go language plugin.
//!
//! Implements [PIPELINE-LANG-TRAIT] for Go using the `tree-sitter-go`
//! grammar ([LANG-CAND-GO]). Normalisation follows the Type-2-invariance
//! principle ([CLONE-TYPE-TAXONOMY]) and the same identifier / literal /
//! trivia collapse the other languages use:
//!
//! - The grammar's identifier leaves — `identifier`, `field_identifier`,
//!   `type_identifier`, `package_identifier`, `blank_identifier`, and
//!   `label_name` — collapse to `"__ident__"` so renamed clones fingerprint
//!   identically. Qualified names stay structural wrappers over those
//!   leaves, so `pkg.Name` keeps a shape distinct from a bare identifier
//!   while each segment collapses — parity with the Python / TypeScript
//!   member-access handling.
//! - Every constant leaf collapses to `"__literal__"`: `int_literal`,
//!   `float_literal`, `imaginary_literal`, `rune_literal`, both string
//!   forms (`interpreted_string_literal`, `raw_string_literal`) together
//!   with their `*_content` bodies and `escape_sequence` (parity with the
//!   ECMAScript string handling), and the predeclared value leaves `true`,
//!   `false`, `nil`, and `iota`. Composite literals (`composite_literal`,
//!   `literal_value`, `literal_element`) and closures (`func_literal`)
//!   stay structural — their shape is the clone signal.
//! - `comment` is dropped as trivia.
//! - All other named node kinds pass through unchanged.
//!
//! Shared walking / interning plumbing lives in [`super::shared`].

use crate::lang::{LanguageSpec, SpecParser};

/// What the Go plugin is made of ([PIPELINE-LANG-TRAIT]): the grammar and
/// the identifier / literal / trivia families emitted by `tree-sitter-go`
/// 0.25.x ([LANG-CAND-GO]).
static SPEC: LanguageSpec = LanguageSpec {
    id: "go",
    file_extensions: &["go"],
    grammar: || tree_sitter_go::LANGUAGE.into(),
    comment_kinds: &["comment"],
    identifier_kinds: &[
        "identifier",
        "field_identifier",
        "type_identifier",
        "package_identifier",
        "blank_identifier",
        "label_name",
    ],
    literal_kinds: &[
        "int_literal",
        "float_literal",
        "imaginary_literal",
        "rune_literal",
        "interpreted_string_literal",
        "interpreted_string_literal_content",
        "raw_string_literal",
        "raw_string_literal_content",
        "escape_sequence",
        "true",
        "false",
        "nil",
        "iota",
    ],
    prologue_kinds: &[],
    refactor: None,
};

/// The Go implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&SPEC);

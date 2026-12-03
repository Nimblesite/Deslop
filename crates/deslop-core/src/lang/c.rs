//! C language plugin.
//!
//! Implements [PIPELINE-LANG-TRAIT] for C using the `tree-sitter-c`
//! grammar ([LANG-CAND-C]). Normalisation follows the Type-2-invariance
//! principle ([CLONE-TYPE-TAXONOMY]) with the same identifier / literal /
//! trivia collapse the other languages use:
//!
//! - Identifier leaves — `identifier`, `field_identifier`,
//!   `type_identifier`, `statement_identifier` (goto labels) and
//!   `primitive_type` — collapse to `"__ident__"`, so a renamed function,
//!   struct member, typedef or label, or an `int` swapped for a `long`,
//!   fingerprints identically (parity with C#'s `predefined_type` and
//!   Rust's `primitive_type`).
//! - Constant leaves collapse to `"__literal__"`: `number_literal`,
//!   `character`, `string_content`, `escape_sequence`, `system_lib_string`
//!   and the `true` / `false` / `null` value leaves. The `string_literal`,
//!   `char_literal` and `concatenated_string` wrappers stay structural so
//!   adjacent-string concatenation keeps a shape distinct from one literal.
//! - `comment` is dropped as trivia.
//! - Everything else, including every preprocessor node, passes through
//!   unchanged. `#include` and `#define` are then kept out of clone
//!   evidence by the boilerplate filter ([LANG-CAND-C-PREPROC]) because
//!   the grammar never parses a macro body.
//!
//! Shared walking / interning plumbing lives in [`super::shared`].

use crate::lang::{LanguageSpec, SpecParser};

/// What the C plugin is made of ([PIPELINE-LANG-TRAIT]): the grammar and
/// the identifier / literal / trivia families emitted by `tree-sitter-c`
/// 0.24.x ([LANG-CAND-C]).
static SPEC: LanguageSpec = LanguageSpec {
    id: "c",
    file_extensions: &["c", "h"],
    grammar: || tree_sitter_c::LANGUAGE.into(),
    comment_kinds: &["comment"],
    identifier_kinds: &[
        "identifier",
        "field_identifier",
        "type_identifier",
        "statement_identifier",
        "primitive_type",
    ],
    literal_kinds: &[
        "number_literal",
        "character",
        "string_content",
        "escape_sequence",
        "system_lib_string",
        "true",
        "false",
        "null",
    ],
    prologue_kinds: &[],
    refactor: None,
};

/// The C implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&SPEC);

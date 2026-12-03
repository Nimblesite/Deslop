//! PHP language plugin.
//!
//! Implements [PIPELINE-LANG-TRAIT] for PHP using the `tree-sitter-php`
//! grammar. Normalisation follows the Type-2-invariance principle
//! ([CLONE-TYPE-TAXONOMY]):
//!
//! - `name` → `"__ident__"` so renamed functions, classes, and bare
//!   identifiers hash identically. `variable_name` is structural
//!   (wraps a `name` child via `$ { ... }`), so the `$` sigil is
//!   anonymous and does not appear in named children — `name` alone
//!   carries the identifier.
//! - `integer`, `float`, `boolean`, `null`, `string`,
//!   `encapsed_string`, `heredoc`, `nowdoc` → `"__literal__"` so
//!   constant edits do not perturb fingerprints. The outer literal
//!   node is renamed; child nodes (e.g. `string_value`, interpolation
//!   expressions) are still walked and normalised.
//! - `comment`, `doc_comment` are dropped.
//! - All other named node kinds pass through unchanged.
//!
//! Shared walking / interning plumbing lives in [`super::shared`].

use crate::lang::{LanguageSpec, SpecParser};

/// What the PHP plugin is made of ([PIPELINE-LANG-TRAIT]): the grammar and
/// the identifier / literal / trivia families emitted by `tree-sitter-php`
/// 0.24.x ([PARSE-PHP-NORMALIZE]). The `<?php` tag every PHP file opens
/// with holds no code, so a generator's banner may follow it
/// ([EXCLUSION-GENERATED-BANNER]).
static SPEC: LanguageSpec = LanguageSpec {
    id: "php",
    file_extensions: &["php"],
    grammar: || tree_sitter_php::LANGUAGE_PHP.into(),
    comment_kinds: &["comment", "doc_comment"],
    identifier_kinds: &["name"],
    literal_kinds: &[
        "integer",
        "float",
        "boolean",
        "null",
        "string",
        "encapsed_string",
        "heredoc",
        "nowdoc",
    ],
    prologue_kinds: &["php_tag"],
    refactor: None,
};

/// The PHP implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&SPEC);

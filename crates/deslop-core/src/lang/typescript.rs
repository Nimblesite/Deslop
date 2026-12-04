//! TypeScript and TSX language plugins.
//!
//! Implements [PIPELINE-LANG-TRAIT] for TypeScript and TSX using the
//! two grammar entry points exposed by `tree-sitter-typescript`.
//! Normalisation is shared with JavaScript in [`super::ecmascript`],
//! keeping the JS/TS surface deliberately small
//! ([LANG-CAND-TYPESCRIPT], [LANG-CAND-JAVASCRIPT]).

use crate::lang::{ecmascript, LanguageSpec, SpecParser};

/// What the TypeScript plugin is made of ([PIPELINE-LANG-TRAIT]).
static TYPESCRIPT_SPEC: LanguageSpec = LanguageSpec {
    id: "typescript",
    file_extensions: &["ts"],
    grammar: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
    comment_kinds: ecmascript::COMMENT_KINDS,
    identifier_kinds: ecmascript::IDENTIFIER_KINDS,
    literal_kinds: ecmascript::LITERAL_KINDS,
    prologue_kinds: &[],
    refactor: None,
};

/// The TypeScript implementation of
/// [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&TYPESCRIPT_SPEC);

/// What the TSX plugin is made of ([PIPELINE-LANG-TRAIT]).
static TSX_SPEC: LanguageSpec = LanguageSpec {
    id: "tsx",
    file_extensions: &["tsx"],
    grammar: || tree_sitter_typescript::LANGUAGE_TSX.into(),
    comment_kinds: ecmascript::COMMENT_KINDS,
    identifier_kinds: ecmascript::IDENTIFIER_KINDS,
    literal_kinds: ecmascript::LITERAL_KINDS,
    prologue_kinds: &[],
    refactor: None,
};

/// The TSX implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static TSX_PARSER: SpecParser = SpecParser(&TSX_SPEC);

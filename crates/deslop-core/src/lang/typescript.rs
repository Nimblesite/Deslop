//! TypeScript and TSX language plugins.
//!
//! Implements [PIPELINE-LANG-TRAIT] for TypeScript and TSX using the
//! two grammar entry points exposed by `tree-sitter-typescript`.
//! Normalisation is shared with JavaScript in [`super::ecmascript`],
//! keeping the JS/TS surface deliberately small
//! ([LANG-CAND-TYPESCRIPT], [LANG-CAND-JAVASCRIPT]).

use tree_sitter::Language;

use crate::lang::{ecmascript, LanguageSpec, SpecParser};

/// A plugin over one of the two grammars, sharing the ECMAScript tables
/// ([PIPELINE-LANG-TRAIT]).
const fn spec(
    id: &'static str,
    file_extensions: &'static [&'static str],
    grammar: fn() -> Language,
) -> LanguageSpec {
    LanguageSpec {
        id,
        file_extensions,
        grammar,
        comment_kinds: ecmascript::COMMENT_KINDS,
        identifier_kinds: ecmascript::IDENTIFIER_KINDS,
        literal_kinds: ecmascript::LITERAL_KINDS,
        prologue_kinds: &[],
        refactor: None,
    }
}

/// What the TypeScript plugin is made of.
static TYPESCRIPT_SPEC: LanguageSpec = spec("typescript", &["ts"], || {
    tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
});

/// The TypeScript implementation of
/// [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&TYPESCRIPT_SPEC);

/// What the TSX plugin is made of.
static TSX_SPEC: LanguageSpec = spec("tsx", &["tsx"], || {
    tree_sitter_typescript::LANGUAGE_TSX.into()
});

/// The TSX implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static TSX_PARSER: SpecParser = SpecParser(&TSX_SPEC);

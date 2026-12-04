//! JavaScript language plugin.
//!
//! Implements [PIPELINE-LANG-TRAIT] for JavaScript and JSX using the
//! `tree-sitter-javascript` grammar. Normalisation is shared with
//! TypeScript in [`super::ecmascript`] so JS and TS differ only by the
//! grammar entry point and extension set ([LANG-CAND-JAVASCRIPT]).

use crate::lang::{ecmascript, LanguageSpec, SpecParser};

/// What the JavaScript plugin is made of ([PIPELINE-LANG-TRAIT]).
static SPEC: LanguageSpec = LanguageSpec {
    id: "javascript",
    file_extensions: &["js", "mjs", "cjs", "jsx"],
    grammar: || tree_sitter_javascript::LANGUAGE.into(),
    comment_kinds: ecmascript::COMMENT_KINDS,
    identifier_kinds: ecmascript::IDENTIFIER_KINDS,
    literal_kinds: ecmascript::LITERAL_KINDS,
    prologue_kinds: &[],
    refactor: None,
};

/// The JavaScript implementation of
/// [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&SPEC);

//! TypeScript and TSX language plugins.
//!
//! Implements [PIPELINE-LANG-TRAIT] for TypeScript and TSX using the
//! two grammar entry points exposed by `tree-sitter-typescript`.
//! Normalisation is shared with JavaScript in [`super::ecmascript`],
//! keeping the JS/TS surface deliberately small
//! ([LANG-CAND-TYPESCRIPT], [LANG-CAND-JAVASCRIPT]).

use crate::lang::{
    ecmascript::{is_comment_kind, normalise_kind},
    LanguageParser, LanguageSpec,
};

/// Stable language identifier reported by [`TypeScriptParser::id`].
const TYPESCRIPT_LANGUAGE_ID: &str = "typescript";
/// Stable language identifier reported by [`TsxParser::id`].
const TSX_LANGUAGE_ID: &str = "tsx";

/// TypeScript implementation of [`LanguageParser`].
#[derive(Debug, Default)]
pub struct TypeScriptParser;

impl TypeScriptParser {
    /// Creates a new parser. Stateless, so it is safe to share across threads.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

/// What the `TypeScriptParser` grammar is made of ([PIPELINE-LANG-TRAIT]).
static TYPESCRIPT_SPEC: LanguageSpec = LanguageSpec {
    id: TYPESCRIPT_LANGUAGE_ID,
    file_extensions: &["ts"],
    grammar: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
    is_comment_kind,
    normalise_kind,
};

impl LanguageParser for TypeScriptParser {
    fn spec(&self) -> &'static LanguageSpec {
        &TYPESCRIPT_SPEC
    }
}

/// TSX implementation of [`LanguageParser`].
#[derive(Debug, Default)]
pub struct TsxParser;

impl TsxParser {
    /// Creates a new parser. Stateless, so it is safe to share across threads.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

/// What the `TsxParser` grammar is made of ([PIPELINE-LANG-TRAIT]).
static TSX_SPEC: LanguageSpec = LanguageSpec {
    id: TSX_LANGUAGE_ID,
    file_extensions: &["tsx"],
    grammar: || tree_sitter_typescript::LANGUAGE_TSX.into(),
    is_comment_kind,
    normalise_kind,
};

impl LanguageParser for TsxParser {
    fn spec(&self) -> &'static LanguageSpec {
        &TSX_SPEC
    }
}

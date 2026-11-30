//! JavaScript language plugin.
//!
//! Implements [PIPELINE-LANG-TRAIT] for JavaScript and JSX using the
//! `tree-sitter-javascript` grammar. Normalisation is shared with
//! TypeScript in [`super::ecmascript`] so JS and TS differ only by the
//! grammar entry point and extension set ([LANG-CAND-JAVASCRIPT]).

use crate::lang::{
    ecmascript::{is_comment_kind, normalise_kind},
    LanguageParser, LanguageSpec,
};

/// Stable language identifier reported by [`JavaScriptParser::id`].
const LANGUAGE_ID: &str = "javascript";

/// JavaScript implementation of [`LanguageParser`].
#[derive(Debug, Default)]
pub struct JavaScriptParser;

impl JavaScriptParser {
    /// Creates a new parser. Stateless, so it is safe to share across threads.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

/// What the `JavaScriptParser` grammar is made of ([PIPELINE-LANG-TRAIT]).
static SPEC: LanguageSpec = LanguageSpec {
    id: LANGUAGE_ID,
    file_extensions: &["js", "mjs", "cjs", "jsx"],
    grammar: || tree_sitter_javascript::LANGUAGE.into(),
    is_comment_kind,
    normalise_kind,
};

impl LanguageParser for JavaScriptParser {
    fn spec(&self) -> &'static LanguageSpec {
        &SPEC
    }
}

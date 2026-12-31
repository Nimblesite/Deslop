//! Language-id to tree-sitter grammar lookup for the cluster-noise filters.
//! Split out of `snippets.rs` to keep every file under the 500-LOC budget.

use crate::lang::shared::parse_source;

/// Parses `source` with the registered tree-sitter grammar for `language`.
pub(crate) fn parse_language_source(
    language: &'static str,
    source: &[u8],
) -> Option<tree_sitter::Tree> {
    grammar_for(language)
        .as_ref()
        .and_then(|grammar| parse_source(language, grammar, source).ok())
}

/// Maps a language id to its tree-sitter grammar.
fn grammar_for(language: &str) -> Option<tree_sitter::Language> {
    match language {
        "python" => Some(tree_sitter_python::LANGUAGE.into()),
        "csharp" => Some(tree_sitter_c_sharp::LANGUAGE.into()),
        "rust" => Some(tree_sitter_rust::LANGUAGE.into()),
        "dart" => Some(tree_sitter_dart::LANGUAGE.into()),
        "javascript" => Some(tree_sitter_javascript::LANGUAGE.into()),
        "typescript" => Some(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
        "tsx" => Some(tree_sitter_typescript::LANGUAGE_TSX.into()),
        "fsharp" => Some(tree_sitter_fsharp::LANGUAGE_FSHARP.into()),
        "go" => Some(tree_sitter_go::LANGUAGE.into()),
        "php" => Some(tree_sitter_php::LANGUAGE_PHP.into()),
        "c" => Some(tree_sitter_c::LANGUAGE.into()),
        "cpp" => Some(tree_sitter_cpp::LANGUAGE.into()),
        "bash" => Some(tree_sitter_bash::LANGUAGE.into()),
        "java" => Some(tree_sitter_java::LANGUAGE.into()),
        _ => None,
    }
}

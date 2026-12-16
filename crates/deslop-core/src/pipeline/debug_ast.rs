//! The CLI's `--debug-ast` dump ([PIPELINE-NORMALIZE-AST]).

use std::path::Path;

use super::corpus::{default_parsers, read_source};
use crate::{error::CoreError, render::render_ast_dump, state::FileRegistry};

/// Parses `path` with the matching language parser and returns a
/// deterministic text dump of the normalised AST ([PIPELINE-NORMALIZE-AST]).
/// Used by the CLI's `--debug-ast` flag — developer tool, not part
/// of the analysis pipeline.
///
/// # Errors
///
/// - [`CoreError::Io`] if the file cannot be read.
/// - [`CoreError::UnsupportedExtension`] if no registered parser
///   claims the file's extension.
/// - Any parser error forwarded from
///   [`crate::lang::LanguageParser::parse_and_normalize`].
pub fn debug_ast_dump(path: &Path) -> Result<String, CoreError> {
    let parsers = default_parsers();
    let Some(parser) = crate::lang::parser_for_path(&parsers, path) else {
        return Err(CoreError::UnsupportedExtension {
            path: path.to_path_buf(),
        });
    };
    let source = read_source(path)?;
    let mut registry = FileRegistry::new();
    let file_id = registry.register(path.to_path_buf());
    let tree = parser.parse_and_normalize(&source, file_id)?;
    Ok(render_ast_dump(&tree))
}

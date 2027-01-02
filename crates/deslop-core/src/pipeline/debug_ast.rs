//! The CLI's `--debug-ast` dump ([PIPELINE-NORMALIZE-AST]).

use std::path::Path;

use super::corpus::{default_parsers, read_source};
use crate::{error::CoreError, render::render_ast_dump, state::FileRegistry};

/// [LANG-CAND-CPP-HEADER] The parser a scan would give this file: a `.h`
/// the C grammar cannot read goes to C++ when C++ reads it better, so the
/// dump shows the tree the pipeline fingerprints.
fn header_parser<'parsers>(
    parsers: &'parsers [Box<dyn crate::lang::LanguageParser>],
    path: &Path,
    source: &[u8],
    claimed: &'parsers dyn crate::lang::LanguageParser,
) -> &'parsers dyn crate::lang::LanguageParser {
    let shared = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| {
            crate::lang::c::is_shared_header(claimed.id(), &extension.to_lowercase())
        });
    if !shared {
        return claimed;
    }
    let language = crate::lang::c::header_language(source);
    parsers
        .iter()
        .map(Box::as_ref)
        .find(|parser| parser.id() == language)
        .unwrap_or(claimed)
}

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
    let parser = header_parser(&parsers, path, &source, parser);
    let mut registry = FileRegistry::new();
    let file_id = registry.register(path.to_path_buf());
    let tree = parser.parse_and_normalize(&source, file_id)?;
    Ok(render_ast_dump(&tree))
}

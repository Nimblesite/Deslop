//! Batch pipeline entry point used by the CLI.
//!
//! Thin wrapper over [`super::session::PipelineSession::initialise`] —
//! batch is "incremental starting from an empty cache." Keeping the
//! two paths identical is a [CLAUDE.md DRY] invariant.

use std::path::Path;

use super::{
    config::PipelineConfig,
    corpus::{default_parsers, read_source},
    session::PipelineSession,
};
use crate::{error::CoreError, render::render_ast_dump, report::Report, state::FileRegistry};

/// Runs the full analysis pipeline and returns a rendered report.
///
/// # Errors
///
/// Returns [`CoreError::Io`] when a discovered source file cannot be read,
/// [`CoreError::ConfigParse`] / [`CoreError::ConfigPattern`] when the
/// exclusion config is malformed, and propagates any [`CoreError`] from
/// the language parser.
pub fn run(config: &PipelineConfig<'_>) -> Result<Report, CoreError> {
    let once = PipelineConfig {
        root: config.root.clone(),
        min_nodes: config.min_nodes,
        config_path: config.config_path.clone(),
        embedding: super::config::EmbeddingSettings {
            mode: config.embedding.mode,
            provider: config.embedding.provider,
            batch_yield: config.embedding.batch_yield,
            progress: config.embedding.progress,
        },
        incremental: config.incremental,
    };
    PipelineSession::report_once(once, None)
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
    let mut registry = FileRegistry::new();
    let file_id = registry.register(path.to_path_buf());
    let tree = parser.parse_and_normalize(&source, file_id)?;
    Ok(render_ast_dump(&tree))
}

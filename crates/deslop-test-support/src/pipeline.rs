//! Deterministic pipeline execution shared by integration suites.

use std::path::Path;

use anyhow::{Context, Result};
use deslop_core::{
    pipeline::{EmbeddingSettings, PipelineSession},
    report::Report,
    EmbeddingMode, EmbeddingProvider,
};

/// Analyses `root` without incremental state, config discovery, batch yields,
/// or progress callbacks, using the requested embedding mode and provider.
///
/// # Errors
///
/// Returns an error when the production pipeline cannot analyse `root`.
pub fn run_pipeline(
    root: &Path,
    min_nodes: u32,
    mode: EmbeddingMode,
    provider: Option<&dyn EmbeddingProvider>,
) -> Result<Report> {
    PipelineSession::initialise(
        root.to_path_buf(),
        min_nodes,
        false,
        None,
        EmbeddingSettings {
            mode,
            provider,
            batch_yield: None,
            progress: None,
        },
    )
    .map(|(_session, report)| report)
    .context("pipeline run")
}

//! Canonical paths to fixtures shared by the workspace's integration suites.

use std::path::{Path, PathBuf};

/// Resolves `name` below a sibling crate's test-data directory.
fn test_data_path(relative: &str, name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(relative)
        .join(name)
}

/// Returns a fixture under `crates/deslop/tests/fixtures`.
#[must_use]
pub fn cli_fixture(name: &str) -> PathBuf {
    test_data_path("deslop/tests/fixtures", name)
}

/// Returns a golden under the LSP code-action fixture directory.
#[must_use]
pub fn code_action_golden(name: &str) -> PathBuf {
    test_data_path("deslop-lsp/tests/fixtures/code_action", name)
}

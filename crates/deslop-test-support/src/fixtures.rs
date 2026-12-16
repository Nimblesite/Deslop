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

/// A one-method C# file in namespace `namespace` whose body runs past
/// `minimum_chars`, for the per-input embedding budget.
#[must_use]
pub fn huge_csharp_source(namespace: &str, minimum_chars: usize) -> String {
    let statement = "            total = total + 1;\n";
    let body = statement.repeat(minimum_chars.div_ceil(statement.len()));
    format!(
        "namespace {namespace} {{ public class Huge {{ public int Run(int seed) {{ var total = seed;\n{body}            return total; }} }} }}\n"
    )
}

/// A Dart widget class whose `build` returns `body`, extending `base` with
/// `marker` above the method: the scaffold Flutter templates stamp.
#[must_use]
pub fn dart_widget_scaffold(body: &str, base: &str, marker: &str) -> String {
    format!(
        "class ExampleApp extends {base} {{\n\
         \x20 const ExampleApp({{super.key}});\n\
         \x20 {marker}\n\
         \x20 Widget build(BuildContext context) {{\n\
         \x20   return MaterialApp(home: {body});\n\
         \x20 }}\n\
         }}\n"
    )
}

//! C# workspace source shared by the core and LSP heap-steadiness suites.

use std::{fs, path::Path};

use anyhow::{Context, Result};

/// A class named after its file whose loop holds `body`.
#[must_use]
pub fn class_source(stem: &str, body: &str) -> String {
    format!(
        "namespace Books\n{{\n    public class {stem}\n    {{\n        public int Settle(int[] amounts)\n        {{\n            var total = 0;\n            foreach (var amount in amounts)\n            {{\n                {body}\n                if (total > 1000)\n                {{\n                    total = total / 2;\n                }}\n            }}\n            return total;\n        }}\n    }}\n}}\n"
    )
}

/// Writes `name` holding a class whose loop contains `body`.
///
/// # Errors
///
/// Returns an error naming `name` when the file cannot be written.
pub fn write_class(root: &Path, name: &str, body: &str) -> Result<()> {
    let stem = name.trim_end_matches(".cs");
    fs::write(root.join(name), class_source(stem, body)).with_context(|| format!("write {name}"))
}

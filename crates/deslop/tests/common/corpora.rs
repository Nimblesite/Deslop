//! Authoring a corpus in code: sibling clone files, the F#
//! literal-table generator, and the "build these files, then report on
//! them" shortcut.
//!
//! Split from `common` proper, which walks a report the tool already
//! rendered. These helpers run before the tool does.

use std::{fs, path::Path};

use serde_json::Value;

use super::{run_report, scan_dir::temp_scan_dir, Result};

/// A genuine copy-pasted F# function — byte-identical across two files.
/// Shared recall-guard source for the #331/#336 shape-only fixtures.
pub(crate) const FSHARP_GENUINE_CLONE: &str = "module ParseHelpers\n\n\
    let accumulate (values: int list) (floor: int) =\n\
    \x20   let mutable total = 0\n\
    \x20   for value in values do\n\
    \x20       if value > floor then\n\
    \x20           total <- total + value * 2\n\
    \x20       else\n\
    \x20           total <- total - 1\n\
    \x20   total\n";

/// One F# module holding a numeric array literal. Same length (same
/// shape) across modules, entirely different values — the #336
/// false-positive family.
pub(crate) fn fsharp_table_file(module_name: &str, seed: usize) -> String {
    let values: Vec<String> = (0_usize..24)
        .map(|index| {
            let mixed = seed
                .saturating_mul(37)
                .saturating_add(index.saturating_mul(13));
            (mixed % 97).to_string()
        })
        .collect();
    format!(
        "module {module_name}\n\nlet lookup = [| {} |]\n",
        values.join("; ")
    )
}

/// The four distinct-value F# table files plus the byte-identical
/// genuine clone pair — the canonical #336 corpus.
pub(crate) fn fsharp_tables_corpus() -> Vec<(String, String)> {
    let modules = ["TablesAlpha", "TablesBeta", "TablesGamma", "TablesDelta"];
    let mut files: Vec<(String, String)> = modules
        .iter()
        .enumerate()
        .map(|(index, module_name)| {
            (
                format!("tables_{index}.fs"),
                fsharp_table_file(module_name, index),
            )
        })
        .collect();
    files.extend(genuine_pair(
        "parse_a.fs",
        "parse_b.fs",
        FSHARP_GENUINE_CLONE,
    ));
    files
}

/// The two byte-identical files forming a genuine-clone recall guard.
pub(crate) fn genuine_pair(first: &str, second: &str, source: &str) -> [(String, String); 2] {
    [
        (first.to_owned(), source.to_owned()),
        (second.to_owned(), source.to_owned()),
    ]
}

/// Creates `dir` and writes each `(name, source)` pair into it: how
/// every suite seeds a scan root it authors in code.
pub(crate) fn write_files<N: AsRef<Path>, S: AsRef<[u8]>>(
    dir: &Path,
    files: &[(N, S)],
) -> Result<()> {
    fs::create_dir_all(dir)?;
    for (name, source) in files {
        fs::write(dir.join(name), source)?;
    }
    Ok(())
}

/// Writes `(file_name, source)` pairs into a temp scan root and returns
/// the rendered report at `min_nodes`, with the temporary owner and scan
/// root so a suite can prove byte-level facts against the fixture source.
/// Config rides along as an ordinary `.deslop.toml` entry in `files` when a
/// test needs a policy override.
pub(crate) fn report_for_with_root(
    files: &[(String, String)],
    min_nodes: u32,
) -> Result<(tempfile::TempDir, std::path::PathBuf, Value)> {
    let (tmp, root) = temp_scan_dir("src")?;
    for (file_name, source) in files {
        fs::write(root.join(file_name), source)?;
    }
    let report = run_report(&root, min_nodes)?;
    Ok((tmp, root, report))
}

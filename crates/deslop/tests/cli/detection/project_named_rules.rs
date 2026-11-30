//! Accuracy rules are general: no verdict may turn on a name one project
//! happens to use. Each copy below is reported when its trait or test is
//! renamed; the same copy must be reported under the name a noise rule
//! was written for ([CLONE-NOISE-RUST-LANGPARSER], [CLONE-NOISE-PY-JWT-HS256]).

use super::*;

const FIXTURE: &str = "project-named-rules";
const NEARLY_IDENTICAL_KIND: &str = "nearly_identical";
const DEFAULT_MIN_NODES: &str = "30";
/// The HS256 signer is small; the floor its copy is judged at.
const SIGNER_MIN_NODES: &str = "10";
const COPIES: usize = 2;
const TOP_RANK: u64 = 1;

/// One copy pair: its folder, node floor and each copy's path and lines.
struct Copied {
    folder: &'static str,
    min_nodes: &'static str,
    occurrences: [(&'static str, u64, u64); COPIES],
    why: &'static str,
}

const COPIED: [Copied; 2] = [
    Copied {
        folder: "rust",
        min_nodes: DEFAULT_MIN_NODES,
        occurrences: [("toml.rs", 1, 25), ("yaml.rs", 1, 25)],
        why: "an `impl LanguageParser` copied with its language literals changed is a copy, \
              whatever the trait is called",
    },
    Copied {
        folder: "python",
        min_nodes: SIGNER_MIN_NODES,
        occurrences: [("src/tokens.py", 7, 16), ("tests/test_tokens.py", 9, 18)],
        why: "an HS256 signer pasted into a test module with renamed parameters is a copy",
    },
];

#[test]
fn copies_are_reported_whatever_names_their_project_uses() -> Result<()> {
    for copied in &COPIED {
        let json = run_min_nodes(&format!("{FIXTURE}/{}", copied.folder), copied.min_nodes)?;
        let clusters = report_clusters(&json)?;
        let top = clusters
            .first()
            .ok_or_else(|| anyhow::anyhow!("{}: nothing reported: {json}", copied.why))?;
        let why = copied.why;
        assert_eq!(
            field(top, "kind").as_str(),
            Some(NEARLY_IDENTICAL_KIND),
            "{why}: {top:#}"
        );
        assert_eq!(field(top, "rank").as_u64(), Some(TOP_RANK), "{why}: {top:#}");
        assert_eq!(located(top), copied.occurrences.to_vec(), "{why}: {top:#}");
    }
    Ok(())
}

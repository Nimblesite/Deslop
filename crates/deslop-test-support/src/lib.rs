//! Cross-crate E2E test helpers shared by the `deslop`, `deslop-lsp`, and
//! `deslop-mcp` integration suites.
//!
//! Each binary crate previously carried its own byte-identical copies of the
//! version-manifest assertion, the LSP `Content-Length` JSON-RPC framing, and
//! the `deslop-lsp` child-spawn idiom. They live here once so the three test
//! suites share a single canonical implementation.
//!
//! Scope note: the LSP wire framing mirrors the shape that the upstream
//! `lspkit-server` toolkit owns on the production side. These are test-only
//! utilities (dev-dependency, never published); they do not duplicate the
//! production protocol shell, which stays in `deslop-lsp` / `deslop-mcp`.

pub mod corpus;
pub mod corpus_confidence;
pub mod corpus_data_table;
pub mod corpus_determinism;
pub mod corpus_judge;
pub mod corpus_measure;
pub mod corpus_precision;
pub mod corpus_record;
pub mod corpus_scope;
pub mod corpus_score;
pub mod enclosure;
pub mod find_similar_fixture;
pub mod fixtures;
/// Generated-table workspaces for the scaling tests.
pub mod generated_tables;
pub mod lsp_position;
pub mod memory_fixture;
pub mod pipeline;
#[cfg(test)]
#[path = "protocol/tests.rs"]
mod protocol_tests;
pub mod reap;
pub mod report_field;
pub mod skip_contract;
pub mod skip_policy;
mod syntax;
pub mod test_target_parity;
/// RFC 3339 UTC timestamps for report names and manifests.
pub mod utc_stamp;
mod workspace_bin;
pub use workspace_bin::workspace_bin;

use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use anyhow::{anyhow, Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

/// Recursively copies the tree at `src` into `dst`, creating directories
/// as needed: how every suite seeds a mutable scan root from a fixture.
///
/// # Errors
///
/// Returns an error naming the path that could not be read or copied.
pub fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    if !src.is_dir() {
        let _bytes = fs::copy(src, dst).with_context(|| format!("copy {}", src.display()))?;
        return Ok(());
    }
    fs::create_dir_all(dst).with_context(|| format!("mkdir {}", dst.display()))?;
    for entry in fs::read_dir(src).with_context(|| format!("read_dir {}", src.display()))? {
        let entry = entry.context("dir entry")?;
        copy_tree(&entry.path(), &dst.join(entry.file_name()))?;
    }
    Ok(())
}

/// Reads `path` as UTF-8 text, naming the file when it cannot be read.
///
/// # Errors
///
/// Returns an error naming `path` when it is missing or unreadable.
pub fn read_text(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("unreadable: {}", path.display()))
}

/// Reads `path` and parses it as JSON, naming the file in either failure.
///
/// # Errors
///
/// Returns an error naming `path` when it is unreadable or not valid JSON.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_str(&read_text(path)?).with_context(|| format!("not JSON: {}", path.display()))
}

/// Writes pretty JSON with a trailing newline, naming `path` on failure.
///
/// # Errors
///
/// Returns an error when serialization fails or `path` cannot be written.
pub fn write_json_pretty(path: &Path, value: &impl Serialize) -> Result<()> {
    let mut rendered = serde_json::to_string_pretty(value)?;
    rendered.push('\n');
    fs::write(path, rendered).with_context(|| format!("cannot write {}", path.display()))
}

/// Appends `.<ext>` to the file name of `base`, returning the new path.
/// E.g. `with_ext("/tmp/report", "json")` is `/tmp/report.json`. Used by the
/// CLI tests to derive the rendered report path from an `--output` prefix.
#[must_use]
pub fn with_ext(base: &Path, ext: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    let mut name = path
        .file_name()
        .map_or_default(std::ffi::OsStr::to_os_string);
    name.push(".");
    name.push(ext);
    path.set_file_name(name);
    path
}

/// Asserts that a `--version --format json` manifest carries the expected
/// shape: `manifestVersion = 1`, the given `name` and `kind`, the supplied
/// `version` string, and the fixed `language = "rust"` / `product = "deslop"`
/// fields every Deslop binary emits.
///
/// # Panics
///
/// Panics (failing the test) when any manifest field is absent or does not
/// match the expected value.
pub fn assert_version_manifest(value: &Value, name: &str, kind: &str, version: &str) {
    assert_eq!(value.get("manifestVersion"), Some(&Value::from(1)));
    assert_eq!(value.get("name"), Some(&Value::from(name)));
    assert_eq!(value.get("version").and_then(Value::as_str), Some(version));
    assert_eq!(value.get("kind"), Some(&Value::from(kind)));
    assert_eq!(value.get("language"), Some(&Value::from("rust")));
    assert_eq!(value.get("product"), Some(&Value::from("deslop")));
}

/// The workspace `package.version` every crate inherits: what `--version`
/// prints for any binary built from this workspace.
pub const WORKSPACE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// [`assert_version_manifest`] for a binary built from this workspace, at
/// [`WORKSPACE_VERSION`] — read once here instead of once per test crate.
///
/// # Panics
///
/// Panics (failing the test) when any manifest field is absent or does not
/// match the expected value.
pub fn assert_workspace_version_manifest(value: &Value, name: &str, kind: &str) {
    assert_version_manifest(value, name, kind, WORKSPACE_VERSION);
}

/// `pairs` as owned `(String, String)` rows: the shape every registry
/// (curated skips, conditional tests, skipped files) compares a scan's
/// output against.
pub fn owned_pairs<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<(String, String)> {
    pairs
        .into_iter()
        .map(|(left, right)| (left.to_owned(), right.to_owned()))
        .collect()
}

/// Writes one LSP-framed (`Content-Length`) payload to a child's stdin.
///
/// # Errors
///
/// Returns an error if writing the header, the body, or the flush fails.
pub fn write_lsp_frame(stdin: &mut ChildStdin, payload: &str) -> Result<()> {
    let header = format!("Content-Length: {}\r\n\r\n", payload.len());
    stdin.write_all(header.as_bytes())?;
    stdin.write_all(payload.as_bytes())?;
    stdin.flush()?;
    Ok(())
}

/// Reads one LSP-framed JSON-RPC response: parses the `Content-Length` header
/// block, reads exactly that many body bytes, and deserialises them as JSON.
///
/// # Errors
///
/// Returns an error if the stream ends early, the `Content-Length` header is
/// missing or unparsable, or the body is not valid JSON.
pub fn read_lsp_frame(reader: &mut BufReader<ChildStdout>) -> Result<Value> {
    let length = read_lsp_content_length(reader)?;
    let mut buf = vec![0_u8; length];
    reader.read_exact(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

/// [MCP-WIRE-FRAMING] An exited child must terminate the header read with an I/O error.
fn read_lsp_content_length(reader: &mut impl BufRead) -> Result<usize> {
    const EOF_MESSAGE: &str = "LSP stream ended while reading frame headers";
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, EOF_MESSAGE).into());
        }
        if line == "\r\n" {
            break;
        }
        if let Some(rest) = line.strip_prefix("Content-Length: ") {
            content_length = Some(rest.trim().parse::<usize>()?);
        }
    }
    content_length.ok_or_else(|| anyhow!("missing Content-Length"))
}

/// Spawns the `deslop-lsp` binary against `root` with piped stdin/stdout and
/// the caller-chosen `stderr` disposition (`Stdio::piped()` to capture,
/// `Stdio::null()` to discard).
///
/// # Errors
///
/// Returns an error if the child process fails to spawn.
pub fn spawn_deslop_lsp(root: &Path, stderr: Stdio) -> Result<Child> {
    let bin = workspace_bin("deslop-lsp");
    Ok(Command::new(bin)
        .arg(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()?)
}

/// The hand-written copy-pasted logic clone used by the shared Dart
/// fixture below: a six-statement method body, duplicated verbatim, large
/// enough to cluster at the suites' `--min-nodes` floors.
const DUPLICATED_DART_METHOD: &str = "  int score(int v) {\n    final w = v * 3;\n    \
     final z = w + v;\n    final q = z - w;\n    final r = q * z;\n    \
     return r + w - v;\n  }\n";

/// Writes the shared "data table + copy-pasted logic" Dart fixture
/// ([RANK-CATEGORY] / [CLONE-NOISE-DART-DATA-TABLE-LITERAL]): a top-level
/// `List<HighlightData>` of near-identical constructor rows that the engine
/// labels `category="data"`, plus a verbatim-duplicated method across
/// `scorer_a.dart` / `scorer_b.dart` that stays `category="logic"`. Used by
/// the #190 demotion suite and the facet-surface suites ([FACET-TESTING])
/// so both categories exist in one corpus.
///
/// # Errors
///
/// Returns an error when the fixture directory or files cannot be written.
pub fn write_dart_data_table_fixture(src: &Path) -> Result<()> {
    use std::fmt::Write as _;
    std::fs::create_dir_all(src)?;
    let mut table = String::from(
        "class HighlightData {\n  const HighlightData({required this.title, \
         required this.wonder, required this.artifactId, required this.culture, \
         required this.date});\n  final String title;\n  final String wonder;\n  \
         final String artifactId;\n  final String culture;\n  final String date;\n}\n\n\
         const List<HighlightData> highlights = [\n",
    );
    let rows: &[(&str, &str, &str, &str)] = &[
        ("Pyramid", "Giza", "Egyptian", "2560 BC"),
        ("Great Wall", "China", "Chinese", "700 BC"),
        ("Petra", "Jordan", "Nabataean", "312 BC"),
        ("Colosseum", "Rome", "Roman", "80 AD"),
        ("Machu Picchu", "Peru", "Inca", "1450 AD"),
        ("Taj Mahal", "India", "Mughal", "1653 AD"),
        ("Chichen Itza", "Mexico", "Mayan", "600 AD"),
        ("Christ Redeemer", "Brazil", "Brazilian", "1931 AD"),
    ];
    for (index, (title, wonder, culture, date)) in rows.iter().enumerate() {
        writeln!(
            table,
            "  HighlightData(title: \"{title}\", wonder: \"{wonder}\", \
             artifactId: \"a{index}\", culture: \"{culture}\", date: \"{date}\"),"
        )
        .unwrap_or_default();
    }
    table.push_str("];\n");
    std::fs::write(src.join("highlight_data.dart"), table)?;
    std::fs::write(
        src.join("scorer_a.dart"),
        format!("class ScorerA {{\n{DUPLICATED_DART_METHOD}}}\n"),
    )?;
    std::fs::write(
        src.join("scorer_b.dart"),
        format!("class ScorerB {{\n{DUPLICATED_DART_METHOD}}}\n"),
    )?;
    Ok(())
}

/// The body both copies of the star-shadow fixture's duplicated method
/// share, byte for byte. One constant, so the two copies cannot drift
/// into a near-miss and the assertions can name the copied bytes.
pub const CSHARP_COPIED_BODY: &str = "        policy.SetCeiling(\"dup\", 250);\n        \
     policy.EnableAlerts(\"dup\");\n        policy.Audit(\"dup\", 250);\n        \
     policy.Commit();\n";

/// The sibling's body: the same four statements over different literals,
/// so it shares the copied pair's normalised shape and none of its bytes.
const CSHARP_SIBLING_BODY: &str = "        policy.SetCeiling(\"alpha\", 100);\n        \
     policy.EnableAlerts(\"alpha\");\n        policy.Audit(\"alpha\", 100);\n        \
     policy.Commit();\n";

/// Wraps `body` in a `Rates.cs` method declaration called `name`.
fn csharp_rate_method(name: &str, body: &str) -> String {
    format!("    public void {name}(RatePolicy policy)\n    {{\n{body}    }}\n")
}

/// Writes the same-file star-shadow fixture ([FUSED-CANDIDATE-BUCKET-STAR]
/// / [FUSED-SHARED-SUBTREE-SAME-FILE]): one `Rates.cs` holding
/// `ApplyDelta` and `ApplyEpsilon` over [`CSHARP_COPIED_BODY`], optionally
/// preceded by `ApplyAlpha` — the same shape carrying different literals.
///
/// The sibling changes no byte of the copied pair. It shares the pair's
/// structural hash, so it joins the pair's bucket and, sorting first,
/// becomes the only member every other member is paired against. The
/// copied pair is then never a candidate at all, and one unrelated
/// sibling hides a copy-paste duplicate.
///
/// # Errors
///
/// Returns an error when the fixture directory or file cannot be written.
pub fn write_csharp_star_shadow_fixture(src: &Path, with_sibling: bool) -> Result<()> {
    std::fs::create_dir_all(src)?;
    let sibling = if with_sibling {
        format!(
            "{}\n",
            csharp_rate_method("ApplyAlpha", CSHARP_SIBLING_BODY)
        )
    } else {
        String::new()
    };
    let copied = csharp_rate_method("ApplyDelta", CSHARP_COPIED_BODY);
    let pasted = csharp_rate_method("ApplyEpsilon", CSHARP_COPIED_BODY);
    std::fs::write(
        src.join("Rates.cs"),
        format!("public class Rates\n{{\n{sibling}{copied}\n{pasted}}}\n"),
    )?;
    Ok(())
}

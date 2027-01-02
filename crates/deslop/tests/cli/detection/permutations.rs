//! [LANG-CAND-JAVA] [LANG-CAND-CPP] [LANG-CAND-BASH] One authored function per
//! language, edited one way at a time and compared with the original.
//!
//! Every expectation follows from what the edit does to the program, never
//! from what a run printed: layout and comments leave the same text
//! (`identical`), names and literals leave a copy (`nearly_identical`), and a
//! changed operator leaves different code, whose normalised tree must differ.

use super::c::spans_in;
use super::*;

#[path = "permutations/bash.rs"]
mod bash;
#[path = "permutations/cpp.rs"]
mod cpp;
#[path = "permutations/java.rs"]
mod java;

const MIN_NODES: &str = "8";
const IDENTICAL: &str = "identical";
const NEARLY_IDENTICAL: &str = "nearly_identical";

/// A replacement applied to the authored source: `(from, to)`.
type Edit = (&'static str, &'static str);

/// One language's authored function and every edit the suite makes to it.
struct Subject {
    language: &'static str,
    extensions: &'static [&'static str],
    source: &'static str,
    /// First and last row of the function in `source`.
    span: (u64, u64),
    /// Edits that change only whitespace or comments.
    trivia: &'static [&'static [Edit]],
    /// Consistent renames, literal changes and rewritten separators.
    near_copies: &'static [&'static [Edit]],
    /// Every name changed at once, laid over each operator edit.
    renames: &'static [Edit],
    /// Single edits that change what the code does.
    operators: &'static [Edit],
}

/// `source` after `edits`; an edit that finds nothing tests nothing, so it fails.
fn edited(source: &str, edits: &[Edit]) -> Result<String> {
    edits
        .iter()
        .try_fold(source.to_owned(), |text, (from, to)| {
            anyhow::ensure!(
                text.contains(from),
                "`{from}` is not in the source:\n{text}"
            );
            Ok(text.replace(from, to))
        })
}

/// `source` after an edit that must land on exactly one place.
fn swapped(source: &str, edit: Edit) -> Result<String> {
    let sites = source.matches(edit.0).count();
    anyhow::ensure!(sites == 1, "`{}` occurs {sites} times, not once", edit.0);
    edited(source, &[edit])
}

/// Scans `files` together and returns the parsed report.
fn scan(files: &[(String, String)]) -> Result<Value> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("scan");
    fs::create_dir(&root)?;
    for (name, text) in files {
        fs::write(root.join(name), text)?;
    }
    let out = outputs_under(tmp.path());
    let _assertion = Command::cargo_bin("deslop")?
        .arg(&root)
        .arg("--output")
        .arg(tmp.path().join(REPORT_OUTPUT_STEM))
        .args([MIN_NODES_FLAG, MIN_NODES, NO_COLOR_FLAG])
        .assert()
        .success();
    Ok(serde_json::from_str(&fs::read_to_string(&out.json)?)?)
}

/// The normalised tree of `text`, kinds and nesting only: offsets move with
/// every layout edit and say nothing about behaviour.
fn shape(text: &str, extension: &str) -> Result<Vec<String>> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join(format!("subject.{extension}"));
    fs::write(&path, text)?;
    let assertion = Command::cargo_bin("deslop")?
        .arg("--debug-ast")
        .arg(&path)
        .assert()
        .success();
    let dump = String::from_utf8(assertion.get_output().stdout.clone())?;
    let rows: Vec<String> = dump
        .lines()
        .map(|row| row.split(" [").next().unwrap_or(row).to_owned())
        .collect();
    anyhow::ensure!(
        !rows
            .iter()
            .any(|row| matches!(row.trim(), "ERROR" | "MISSING")),
        "the edited source must still parse:\n{text}\n{dump}"
    );
    Ok(rows)
}

fn kind_of(cluster: &Value) -> Option<&str> {
    cluster.get("kind").and_then(Value::as_str)
}

/// True when `cluster` holds the whole function in `file`. No edit here
/// removes a row, so a whole function spans at least its authored rows.
fn holds_whole_function(cluster: &Value, file: &str, rows: u64) -> bool {
    spans_in(cluster, file)
        .iter()
        .any(|(start, end)| end.saturating_sub(*start).saturating_add(1) >= rows)
}

impl Subject {
    fn extension(&self) -> Result<&'static str> {
        self.extensions
            .first()
            .copied()
            .ok_or_else(|| anyhow::anyhow!("{} names no extension", self.language))
    }

    /// Scans `files` in one run: each is read as this language, and one
    /// cluster of `kind` holds the whole function in every one of them.
    fn assert_one_family(&self, files: &[(String, String)], kind: &str) -> Result<()> {
        let report = scan(files)?;
        assert_eq!(
            usize::try_from(require_u64(&report, "/files_analysed", "report")?)?,
            files.len(),
            "{}: every file must be analysed",
            self.language
        );
        for (file, _) in files {
            let row = row_for_path(per_file_metrics(&report), file);
            assert_eq!(
                row.and_then(|row| row.get("language"))
                    .and_then(Value::as_str),
                Some(self.language),
                "{file} must be read as {}",
                self.language
            );
        }
        let rows = self.span.1.saturating_sub(self.span.0).saturating_add(1);
        let clusters = require_array(&report, "/clusters", "report")?;
        let family = clusters.iter().any(|cluster| {
            kind_of(cluster) == Some(kind)
                && files
                    .iter()
                    .all(|(file, _)| holds_whole_function(cluster, file, rows))
        });
        assert!(
            family,
            "{}: no {kind} cluster holds the function in all of {:?}: {clusters:#?}",
            self.language,
            files.iter().map(|(file, _)| file).collect::<Vec<_>>()
        );
        Ok(())
    }

    /// Every claimed extension reaches the same parser and joins one family.
    fn assert_every_extension_is_analysed(&self) -> Result<()> {
        let mut files = vec![(
            format!("original.{}", self.extension()?),
            self.source.to_owned(),
        )];
        files.extend(
            self.extensions
                .iter()
                .map(|extension| (format!("copy.{extension}"), self.source.to_owned())),
        );
        self.assert_one_family(&files, IDENTICAL)
    }

    /// Each set of edits keeps the tree, and all of them join the original in
    /// one family of `kind`.
    fn assert_copies(&self, cases: &[&[Edit]], kind: &str) -> Result<()> {
        let extension = self.extension()?;
        let original = shape(self.source, extension)?;
        let mut files = vec![(format!("original.{extension}"), self.source.to_owned())];
        for (index, edits) in cases.iter().enumerate() {
            let text = edited(self.source, edits)?;
            assert_eq!(
                shape(&text, extension)?,
                original,
                "{} {edits:?}: same tree",
                self.language
            );
            files.push((format!("copy{index}.{extension}"), text));
        }
        self.assert_one_family(&files, kind)
    }

    /// Each operator edit changes the tree, alone and under a full rename. No
    /// two edits may share a tree.
    fn assert_operators_are_told_apart(&self) -> Result<()> {
        let extension = self.extension()?;
        let mut seen = vec![(String::from("original"), shape(self.source, extension)?)];
        for edit in self.operators {
            let text = swapped(self.source, *edit)?;
            let tree = shape(&text, extension)?;
            let context = format!("{} {edit:?}", self.language);
            for (other, known) in &seen {
                assert_ne!(&tree, known, "{context} has the same tree as {other}");
            }
            assert_eq!(
                shape(&edited(&text, self.renames)?, extension)?,
                tree,
                "{context}: a rename must not hide or add a difference"
            );
            seen.push((format!("{edit:?}"), tree));
        }
        Ok(())
    }
}

/// Declares the four permutation tests of one language's `SUBJECT`.
macro_rules! permutation_tests {
    () => {
        #[test]
        fn every_claimed_extension_is_analysed() -> Result<()> {
            SUBJECT.assert_every_extension_is_analysed()
        }

        #[test]
        fn layout_and_comments_leave_identical_code() -> Result<()> {
            SUBJECT.assert_copies(SUBJECT.trivia, IDENTICAL)
        }

        #[test]
        fn names_and_literals_leave_a_near_copy() -> Result<()> {
            SUBJECT.assert_copies(SUBJECT.near_copies, NEARLY_IDENTICAL)
        }

        #[test]
        fn every_operator_swap_is_different_code() -> Result<()> {
            SUBJECT.assert_operators_are_told_apart()
        }
    };
}
use permutation_tests;

//! Generated-table workspaces for the scaling tests ([DECISION-PAIRWISE-BOUND],
//! [DECISION-MEMBER-WALK]): the shapes that pinned `deslop-lsp` 0.52.1 on a
//! Flutter checkout, written at any row count, beside one function copied to
//! known lines so a test can assert the copy is still found.
//!
//! Three table shapes, each one row shape repeated with different values:
//! a class of icon constants (one wide parent holding every row), files of
//! coordinate rows as a path generator writes them, and a list of rows that
//! hold four strings each. Every value is derived from the row number, so the
//! same arguments always write the same bytes.

use std::{fmt::Write as _, fs, path::Path};

use anyhow::{Context, Result};

/// The icon class, as Flutter's `icons.dart` declares it.
pub const ICON_TABLE_FILE: &str = "icons.dart";
/// The table of four-string rows.
pub const STRING_TABLE_FILE: &str = "catalogue.dart";
/// The folder of coordinate tables.
pub const COORDINATE_DIR: &str = "animated_icons";
/// The two files holding the copied function, and the file holding its edit.
pub const COPY_FILES: [&str; 2] = ["ledger_north.dart", "ledger_south.dart"];
/// The file whose function is the copy with one statement changed.
pub const EDITED_COPY_FILE: &str = "ledger_west.dart";
/// Lines the copied function spans in each of [`COPY_FILES`], 1-based.
pub const COPY_LINES: (u64, u64) = (4, 15);
/// Coordinate rows written to each generated file.
const COORDINATE_ROWS_PER_FILE: usize = 1_500;
/// Styles each icon comes in.
const STYLES_PER_ICON: usize = 4;
/// The four styles of one icon: font class suffix, name suffix, doc note, and
/// the first code point of the style's own block.
const ICON_STYLES: [(&str, &str, &str, usize); STYLES_PER_ICON] = [
    ("", "", "", 0x1_0000),
    ("-sharp", "_sharp", " (sharp)", 0x2_0000),
    ("-round", "_rounded", " (round)", 0x3_0000),
    ("-outlined", "_outlined", " (outlined)", 0x4_0000),
];
/// Multiplier and modulus that spread the x coordinates so no two rows match.
const X_SPREAD: (usize, usize) = (7_919, 100_003);
/// Multiplier and modulus that spread the y coordinates.
const Y_SPREAD: (usize, usize) = (104_729, 100_019);
/// Coordinates are written to three decimal places.
const COORDINATE_SCALE: usize = 1_000;

/// How many rows each table of a workspace holds.
#[derive(Clone, Copy, Debug)]
pub struct TableRows {
    /// Icon constants in the one icon class.
    pub icons: usize,
    /// Coordinate rows across the generated files.
    pub coordinates: usize,
    /// Rows of four strings.
    pub strings: usize,
}

impl TableRows {
    /// Every row the workspace holds.
    #[must_use]
    pub const fn total(self) -> usize {
        self.icons
            .saturating_add(self.coordinates)
            .saturating_add(self.strings)
    }
}

/// Writes the tables and the copied function under `root`.
///
/// # Errors
///
/// Returns an error naming the file that could not be written.
pub fn write_workspace(root: &Path, rows: TableRows) -> Result<()> {
    write(&root.join(ICON_TABLE_FILE), &icon_table(rows.icons)?)?;
    write(&root.join(STRING_TABLE_FILE), &string_table(rows.strings)?)?;
    let coordinates = root.join(COORDINATE_DIR);
    fs::create_dir_all(&coordinates).context("create the coordinate folder")?;
    for (file, first) in (0..rows.coordinates)
        .step_by(COORDINATE_ROWS_PER_FILE)
        .enumerate()
    {
        let count = COORDINATE_ROWS_PER_FILE.min(rows.coordinates.saturating_sub(first));
        let path = coordinates.join(format!("path_{file:03}.g.dart"));
        write(&path, &coordinate_table(file, first, count)?)?;
    }
    for (file, region) in COPY_FILES.into_iter().zip(["north", "south"]) {
        write(&root.join(file), &ledger(region, "total -= rate;"))?;
    }
    write(
        &root.join(EDITED_COPY_FILE),
        &ledger("west", "total -= rate * 2;"),
    )
}

/// Writes one file, naming it on failure.
fn write(path: &Path, text: &str) -> Result<()> {
    fs::write(path, text).with_context(|| format!("write {}", path.display()))
}

/// A class of `rows` icon constants, each under its own doc comment. Icons
/// come in families of four styles, as Flutter's do, so neighbouring rows
/// share a name and differ in a suffix and a code point: near copies that
/// recovery welds into one large component.
fn icon_table(rows: usize) -> Result<String> {
    let mut text = String::from("abstract final class Icons {\n");
    for row in 0..rows {
        let family = row / STYLES_PER_ICON;
        let (font, suffix, note, block) = ICON_STYLES
            .get(row % STYLES_PER_ICON)
            .copied()
            .unwrap_or_default();
        let code = block.saturating_add(family);
        writeln!(
            text,
            "  /// <i class=\"material-icons{font} md-36\">icon_{family}</i> &#x2014; material icon named \"icon {family}\"{note}.\n  static const IconData icon_{family}{suffix} = IconData(0x{code:x}, fontFamily: 'MaterialIcons');\n"
        )?;
    }
    text.push_str("}\n");
    Ok(text)
}

/// One generated file of `count` coordinate rows, numbered from `first`.
fn coordinate_table(file: usize, first: usize, count: usize) -> Result<String> {
    let mut text = format!(
        "// AUTOGENERATED FILE DO NOT EDIT!\npart of material_animated_icons;\n\nconst _AnimatedIconData _$path_{file} = _AnimatedIconData(Size(96.0, 96.0), <_PathFrames>[\n  _PathFrames(\n    commands: <_PathCommand>[\n      _PathMoveTo(<Offset>[\n"
    );
    for row in first..first.saturating_add(count) {
        let (x, y) = (coordinate(row, X_SPREAD), coordinate(row, Y_SPREAD));
        writeln!(text, "          Offset({x}, {y}),")?;
    }
    text.push_str("      ]),\n    ],\n  ),\n]);\n");
    Ok(text)
}

/// A coordinate unique to `row`, to three decimal places.
fn coordinate(row: usize, (step, span): (usize, usize)) -> String {
    let spread = row.wrapping_mul(step).checked_rem(span).unwrap_or(row);
    format!(
        "{}.{:03}",
        spread / COORDINATE_SCALE,
        spread % COORDINATE_SCALE
    )
}

/// A list of `rows` rows that hold four strings each, no two rows alike.
fn string_table(rows: usize) -> Result<String> {
    let mut text = String::from("const List<List<String>> catalogue = <List<String>>[\n");
    for row in 0..rows {
        writeln!(
            text,
            "  <String>['sku-{row:06}', 'bin-{row:06}', 'lot-{row:06}', 'bay-{row:06}'],"
        )?;
    }
    text.push_str("];\n");
    Ok(text)
}

/// A file whose function settles a ledger; `fallback` is its one edited line.
fn ledger(region: &str, fallback: &str) -> String {
    format!(
        "// Ledger settlement for the {region} region.\nconst String ledgerRegion = '{region}';\n\ndouble settleLedger(List<double> amounts, double rate) {{\n  var total = 0.0;\n  for (final amount in amounts) {{\n    if (amount > rate) {{\n      total += amount * rate;\n    }} else {{\n      {fallback}\n    }}\n  }}\n  final count = amounts.isEmpty ? 1 : amounts.length;\n  return total / count;\n}}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small workspace: enough rows to span two coordinate files.
    const ROWS: TableRows = TableRows {
        icons: 40,
        coordinates: 1_700,
        strings: 25,
    };
    /// Files the small workspace holds: two tables, two coordinate files, three ledgers.
    const EXPECTED_FILES: usize = 7;

    fn count(text: &str, needle: &str) -> usize {
        text.matches(needle).count()
    }

    #[test]
    fn every_table_holds_the_rows_asked_for() -> Result<()> {
        let dir = tempfile::tempdir()?;
        write_workspace(dir.path(), ROWS)?;
        let read = |name: &str| fs::read_to_string(dir.path().join(name));
        assert_eq!(
            count(&read(ICON_TABLE_FILE)?, "static const IconData"),
            ROWS.icons
        );
        assert_eq!(
            count(&read(STRING_TABLE_FILE)?, "<String>['sku-"),
            ROWS.strings
        );
        let first = read("animated_icons/path_000.g.dart")?;
        let second = read("animated_icons/path_001.g.dart")?;
        assert_eq!(count(&first, "Offset("), COORDINATE_ROWS_PER_FILE);
        assert_eq!(
            count(&first, "Offset(").saturating_add(count(&second, "Offset(")),
            ROWS.coordinates
        );
        assert_eq!(ROWS.total(), 1_765);
        let files = walk(dir.path())?;
        assert_eq!(
            files, EXPECTED_FILES,
            "no file beyond the tables and ledgers"
        );
        Ok(())
    }

    #[test]
    fn the_copies_match_byte_for_byte_below_their_headers_and_the_edit_differs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        write_workspace(dir.path(), ROWS)?;
        let body = |name: &str| -> Result<String> {
            let text = fs::read_to_string(dir.path().join(name))?;
            let (first, last) = COPY_LINES;
            Ok(text
                .lines()
                .skip(usize::try_from(first.saturating_sub(1))?)
                .take(usize::try_from(
                    last.saturating_sub(first).saturating_add(1),
                )?)
                .collect::<Vec<_>>()
                .join("\n"))
        };
        let north = body(COPY_FILES[0])?;
        assert!(north.starts_with("double settleLedger("), "{north}");
        assert!(north.ends_with('}'), "{north}");
        assert_eq!(north, body(COPY_FILES[1])?);
        let west = body(EDITED_COPY_FILE)?;
        assert_ne!(north, west);
        assert_eq!(count(&west, "total -= rate * 2;"), 1);
        Ok(())
    }

    #[test]
    fn the_same_arguments_write_the_same_bytes() -> Result<()> {
        let (one, two) = (tempfile::tempdir()?, tempfile::tempdir()?);
        write_workspace(one.path(), ROWS)?;
        write_workspace(two.path(), ROWS)?;
        for name in [
            ICON_TABLE_FILE,
            STRING_TABLE_FILE,
            "animated_icons/path_001.g.dart",
        ] {
            assert_eq!(
                fs::read(one.path().join(name))?,
                fs::read(two.path().join(name))?,
                "{name}"
            );
        }
        Ok(())
    }

    /// Files under `dir`, at any depth.
    fn walk(dir: &Path) -> Result<usize> {
        let mut files = 0_usize;
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            files = files.saturating_add(if path.is_dir() { walk(&path)? } else { 1 });
        }
        Ok(files)
    }
}

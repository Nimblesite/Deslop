//! [LIVE-FILE-LOOKUP] A file's duplicates are its own: a file of the same name
//! in a parent folder never answers for it (gh #718).

use std::{fs, path::Path};

use anyhow::Result;
use common::{
    mcp_calls::{call_tool, structured_tool_result},
    mcp_child::McpChild,
    mcp_wire::{CLUSTERS_POINTER, DUPLICATES_TOOL, PATH_FIELD, TOTAL_CLUSTERS_POINTER},
    value_array, value_get,
};
use serde_json::{json, Value};
use tempfile::TempDir;

use crate::common;

const CLIENT_NAME: &str = "duplicates-same-name-test";
const CLUSTERS_HIDDEN_POINTER: &str = "/clusters_hidden";
const COPIED: &str = "Alpha.cs";
const COPY: &str = "Beta.cs";
const HIDDEN_COPIED: &str = "One.g.cs";
const HIDDEN_COPY: &str = "Two.g.cs";
const FOLDER: &str = "sub";
/// Longer than every fixture file, so a range from zero covers each whole file.
const PAST_END: u64 = 100_000;
const UNRELATED: &str = "namespace Other { public class Holder { public string Name; } }\n";

const VISIBLE: &str = r"namespace Demo {
    public class Service {
        public int Compute(int seed, int factor) {
            var total = seed + factor;
            for (var i = 0; i < factor; i++) {
                total = total * 2 + i - seed;
            }
            return total;
        }
    }
}
";

const GENERATED: &str = r"namespace Generated {
    public class Router {
        public long Hash(long start, long limit, long salt) {
            var current = start ^ salt;
            if (limit > 10) {
                current = (current << 3) + limit - salt;
            } else {
                current = (current >> 1) + start * 5;
            }
            return current ^ (limit + 17);
        }
    }
}
";

/// A visible pair and a hidden pair at the root, and an unrelated file in a
/// folder under the name of one member of each pair.
fn seed(root: &Path) -> Result<()> {
    let folder = root.join(FOLDER);
    fs::create_dir_all(&folder)?;
    for (name, source) in [
        (COPIED, VISIBLE),
        (COPY, VISIBLE),
        (HIDDEN_COPIED, GENERATED),
        (HIDDEN_COPY, GENERATED),
    ] {
        fs::write(root.join(name), source)?;
    }
    fs::write(folder.join(COPIED), UNRELATED)?;
    fs::write(folder.join(HIDDEN_COPIED), UNRELATED)?;
    Ok(())
}

/// Visible and hidden groups the server lists for `args`.
fn counts(child: &mut McpChild, args: &Value) -> Result<(Option<u64>, Option<u64>, Value)> {
    let page = structured_tool_result(&call_tool(child, DUPLICATES_TOOL, args)?)?;
    let count = |pointer| value_get(&page, pointer).map(|count| count.as_u64());
    Ok((
        count(TOTAL_CLUSTERS_POINTER)?,
        count(CLUSTERS_HIDDEN_POINTER)?,
        page,
    ))
}

/// Asserts what one file answers, whole and by range, however it is named.
fn assert_file(child: &mut McpChild, root: &Path, file: &str, expected: (u64, u64)) -> Result<()> {
    let absolute = root.join(file).to_string_lossy().into_owned();
    for path in [file.to_owned(), absolute] {
        for args in [
            json!({ (PATH_FIELD): path }),
            json!({ (PATH_FIELD): path, "start_byte": 0, "end_byte": PAST_END }),
        ] {
            let (shown, hidden, page) = counts(child, &args)?;
            assert_eq!(
                (shown, hidden),
                (Some(expected.0), Some(expected.1)),
                "{args} must answer for {file} alone: {page}"
            );
            assert_eq!(
                u64::try_from(value_array(&page, CLUSTERS_POINTER)?.len())?,
                expected.0,
                "{args}: the page lists every group it counts"
            );
        }
    }
    Ok(())
}

#[test]
fn a_file_never_answers_for_its_namesake_in_another_folder() -> Result<()> {
    let workspace = TempDir::new()?;
    seed(workspace.path())?;
    let mut child = McpChild::spawn(workspace.path(), &[])?;
    let _init = child.initialize(CLIENT_NAME)?;
    let (shown, hidden, page) = counts(&mut child, &json!({}))?;
    assert_eq!((shown, hidden), (Some(1), Some(1)), "one pair each: {page}");
    for (file, expected) in [
        (COPIED.to_owned(), (1, 0)),
        (COPY.to_owned(), (1, 0)),
        (HIDDEN_COPIED.to_owned(), (0, 1)),
        (HIDDEN_COPY.to_owned(), (0, 1)),
        (format!("{FOLDER}/{COPIED}"), (0, 0)),
        (format!("{FOLDER}/{HIDDEN_COPIED}"), (0, 0)),
    ] {
        assert_file(&mut child, workspace.path(), &file, expected)?;
    }
    let _ = child.finish();
    Ok(())
}

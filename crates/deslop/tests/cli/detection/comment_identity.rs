//! [CLONE-BUCKETS-IDENTICAL] A comment is not code: copies that differ only
//! in their comments are Identical, in every language's comment syntax.

use super::*;

const FIXTURE: &str = "comment-identity";
const DEFAULT_MIN_NODES: &str = "30";
const IDENTICAL_KIND: &str = "identical";
const NEARLY_IDENTICAL_KIND: &str = "nearly_identical";
const COPIES: usize = 2;

/// One copied function: its kind, rank, and each copy's path and lines.
struct Copy {
    kind: &'static str,
    rank: u64,
    occurrences: [(&'static str, u64, u64); COPIES],
    why: &'static str,
}

/// Every pair the fixture holds, in rank order.
const COPIED: [Copy; 4] = [
    Copy {
        kind: IDENTICAL_KIND,
        rank: 1,
        occurrences: [("py/left.py", 1, 8), ("py/right.py", 1, 8)],
        why: "the copies differ only in `#` comments, moved and reworded",
    },
    Copy {
        kind: NEARLY_IDENTICAL_KIND,
        rank: 2,
        occurrences: [("literal/left.ts", 1, 6), ("literal/right.ts", 1, 6)],
        why: "`\"// keep\"` and `\"// drop\"` are string literals, not comments: content differs",
    },
    Copy {
        kind: IDENTICAL_KIND,
        rank: 3,
        occurrences: [("ts/left.ts", 2, 9), ("ts/right.ts", 4, 12)],
        why: "the copies differ only in a trailing `//` comment and a `/* */` line",
    },
    Copy {
        kind: IDENTICAL_KIND,
        rank: 4,
        occurrences: [("c/left.c", 2, 13), ("c/right.c", 2, 14)],
        why: "the copies differ only in block and line comments, one spanning two lines",
    },
];

#[test]
fn copies_that_differ_only_in_comments_are_identical() -> Result<()> {
    let json = run_min_nodes(FIXTURE, DEFAULT_MIN_NODES)?;
    let clusters = report_clusters(&json)?;
    assert_eq!(clusters.len(), COPIED.len(), "one cluster per copy: {json}");
    for (cluster, copy) in clusters.iter().zip(&COPIED) {
        let why = copy.why;
        assert_eq!(
            field(cluster, "kind").as_str(),
            Some(copy.kind),
            "{why}: {cluster:#}"
        );
        assert_eq!(
            field(cluster, "rank").as_u64(),
            Some(copy.rank),
            "{why}: {cluster:#}"
        );
        assert_eq!(
            located(cluster),
            copy.occurrences.to_vec(),
            "{why}: {cluster:#}"
        );
    }
    Ok(())
}

/// `(path, start_line, end_line)` of each occurrence, in path order.
fn located(cluster: &Value) -> Vec<(&str, u64, u64)> {
    let mut rows: Vec<(&str, u64, u64)> = field(cluster, "occurrences")
        .as_array()
        .into_iter()
        .flatten()
        .map(|occurrence| {
            let row = |key| field(occurrence, key).as_u64().unwrap_or_default();
            (
                field(occurrence, "path").as_str().unwrap_or_default(),
                row("start_line"),
                row("end_line"),
            )
        })
        .collect();
    rows.sort_unstable();
    rows
}

//! [LANG-CAND-CPP-HEADER] [PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE]
//! Live edits to `.h` headers must apply the same C-vs-C++ content routing as
//! cold discovery: editing a C++ `.h` keeps it `cpp` and clustered with `.hpp`,
//! and rewriting a C `.h` into C++ transitions it live from `c` to `cpp`.

#![cfg(feature = "live")]

use std::{fs, path::Path};

use anyhow::{Context, Result};
use deslop_core::report::Report;

use crate::common::{live_edits::comparable, live_session};

/// A C++ class body inside a namespace (unparseable as C, >30 AST nodes).
const CPP_PANEL_HEADER: &str = "\
#pragma once
#include <vector>
namespace ui {
class Panel {
public:
    int sum_scores(const std::vector<int>& values, int ceiling) const {
        int total = 0;
        int accepted = 0;
        for (int value : values) {
            if (value <= 0) {
                continue;
            }
            int bounded = value > ceiling ? ceiling : value;
            total += bounded;
            accepted += 1;
        }
        return accepted > 0 ? total / accepted : 0;
    }
};
}
";

/// A renamed C++ class copy placed in a `.h` header (`widget.h`).
const CPP_WIDGET_HEADER: &str = "\
#pragma once
#include <vector>
namespace view {
class Widget {
public:
    int tally_points(const std::vector<int>& scores, int limit) const {
        int acc = 0;
        int count = 0;
        for (int score : scores) {
            if (score <= 0) {
                continue;
            }
            int clamped = score > limit ? limit : score;
            acc += clamped;
            count += 1;
        }
        return count > 0 ? acc / count : 0;
    }
};
}
";

/// Pure C header using C++ keywords (`class`, `new`) as identifiers.
const PURE_C_HEADER: &str = "\
#ifndef LEGACY_H
#define LEGACY_H
int classify_record(int class, int new) {
    return class + new;
}
#endif
";

/// Asserts `file` appears in `report`'s per-file rows with `expected_language`.
fn assert_file_language(report: &Report, file: &str, expected_language: &str, step: &str) {
    assert!(
        report.metrics.per_file.iter().any(|row| {
            row.path.ends_with(file) && row.language.as_deref() == Some(expected_language)
        }),
        "{step}: expected {file} language={expected_language}, got {:?}",
        report.metrics.per_file
    );
}

/// Asserts some cluster in `report` spans all `expected_files` under `cpp`.
fn assert_cpp_cluster_spans(report: &Report, expected_files: &[&str], step: &str) {
    let found = report.clusters.iter().any(|cluster| {
        expected_files.iter().all(|file| {
            cluster
                .occurrences
                .iter()
                .any(|occ| occ.path.ends_with(file) && occ.language == "cpp")
        })
    });
    assert!(
        found,
        "{step}: expected a cpp cluster spanning {expected_files:?}, got {:?}",
        report.clusters
    );
}

/// Asserts `live` matches a fresh cold session rooted at `root`.
fn assert_matches_cold(live: &Report, root: &Path, step: &str) -> Result<()> {
    let cold = live_session(root)?.report();
    assert_eq!(
        comparable(live)?,
        comparable(&cold)?,
        "{step}: live report differs from cold"
    );
    Ok(())
}

#[test]
fn live_edits_to_shared_c_and_cpp_headers_match_cold_session() -> Result<()> {
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    let panel = root.join("panel.hpp");
    let widget = root.join("widget.h");
    let legacy = root.join("legacy.h");
    fs::write(&panel, CPP_PANEL_HEADER)?;
    fs::write(&widget, CPP_WIDGET_HEADER)?;
    fs::write(&legacy, PURE_C_HEADER)?;

    let mut session = live_session(root)?;
    let initial = session.report();
    assert_file_language(&initial, "widget.h", "cpp", "initial cold scan");
    assert_file_language(&initial, "legacy.h", "c", "initial cold scan");
    assert_cpp_cluster_spans(&initial, &["panel.hpp", "widget.h"], "initial cold scan");
    assert_matches_cold(&initial, root, "initial cold scan")?;

    // Edit widget.h (still C++): live reconcile must keep `cpp` and its cluster.
    fs::write(&widget, format!("// edited live\n{CPP_WIDGET_HEADER}"))?;
    drop(session.apply_changes(&[widget]).context("edit widget.h")?);
    let after_edit = session.report();
    assert_file_language(&after_edit, "widget.h", "cpp", "live C++ .h edit");
    assert_cpp_cluster_spans(&after_edit, &["panel.hpp", "widget.h"], "live C++ .h edit");
    assert_matches_cold(&after_edit, root, "live C++ .h edit")?;

    // Rewrite legacy.h from C to C++: live reconcile must transition `c` -> `cpp`
    // and join the cluster with `panel.hpp` and `widget.h`.
    fs::write(&legacy, CPP_WIDGET_HEADER.replace("Widget", "LegacyBox"))?;
    drop(
        session
            .apply_changes(&[legacy])
            .context("transition legacy.h")?,
    );
    let after_transition = session.report();
    assert_file_language(&after_transition, "legacy.h", "cpp", "live C->C++ .h");
    assert_cpp_cluster_spans(
        &after_transition,
        &["panel.hpp", "widget.h", "legacy.h"],
        "live C->C++ .h",
    );
    assert_matches_cold(&after_transition, root, "live C->C++ .h")?;
    Ok(())
}

//! [LANG-CAND-CPP] C++ goes through the same CLI as every language, on the
//! kind tables it shares with C.

use super::c::{require_cluster_with_spans, spans_in};
use super::*;

const SMALL_FIXTURE: &str = "cpp-small";
const SMALL_MIN_NODES: &str = "10";
const SMALL_FIRST: &str = "alpha.cpp";
const SMALL_SECOND: &str = "beta.cpp";
const TYPE3_FIXTURE: &str = "cpp-type3";
const TYPE3_MIN_NODES: &str = "8";
const TYPE3_FIRST: &str = "delta.cpp";
const TYPE3_SECOND: &str = "epsilon.cpp";
const DISSIMILAR_FIXTURE: &str = "cpp-dissimilar-functions";
const DISSIMILAR_MIN_NODES: &str = "8";
const MEMBERS_FIXTURE: &str = "cpp-member-declarations";
const MEMBERS_MIN_NODES: &str = "8";
/// `shape.hpp`, `socket.hpp`, `checksum_a.cpp` and `checksum_b.cpp`.
const MEMBERS_FILE_COUNT: u64 = 4;
const MEMBERS_FIRST: &str = "checksum_a.cpp";
const MEMBERS_SECOND: &str = "checksum_b.cpp";
/// The checksum loop both sources copied, by row.
const MEMBERS_COPY: (u64, u64) = (3, 12);
const MEMBERS_HEADERS: [&str; 2] = ["shape.hpp", "socket.hpp"];
const ROUTING_FIXTURE: &str = "cpp-header-routing";
const ROUTING_MIN_NODES: &str = "8";
/// `widget.h`, `panel.hpp` and `legacy.h`.
const ROUTING_FILE_COUNT: u64 = 4;
const ROUTING_CPP_HEADER: &str = "widget.h";
const ROUTING_HPP_HEADER: &str = "panel.hpp";
const ROUTING_C_HEADER: &str = "legacy.h";
/// Missing one operand: one broken node under either grammar, a tie.
const ROUTING_TIED_HEADER: &str = "unbalanced.h";
/// The class each C++ header copied, namespace braces included, by row.
const ROUTING_COPY: (u64, u64) = (4, 21);
const LANGUAGE_LABEL: &str = "C++";
const LANGUAGE_ID: &str = "cpp";
const C_LANGUAGE_ID: &str = "c";

/// The parser identity the per-file row for `file` carries.
fn file_language<'a>(report: &'a Value, file: &str) -> Result<&'a str> {
    let rows = per_file_metrics(report);
    row_for_path(rows, file)
        .and_then(|row| row.get("language"))
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("{file} has no language in per-file rows: {rows:#?}"))
}

// [LANG-CAND-CPP] Type-2: the same function with every identifier and its
// namespace renamed, over `std::vector` and a range-for.
#[test]
fn detects_type2_clone_in_cpp_fixture() -> Result<()> {
    let json = run_min_nodes(SMALL_FIXTURE, SMALL_MIN_NODES)?;
    let cluster = require_type2_cluster(&json, SMALL_FIRST, SMALL_SECOND)?;
    for occurrence in require_array(&cluster, "/occurrences", "C++ Type-2 cluster")? {
        assert_eq!(
            occurrence.get("language").and_then(Value::as_str),
            Some(LANGUAGE_ID),
            "every occurrence carries the C++ parser identity: {occurrence}"
        );
    }
    Ok(())
}

// [FUSED-SIGNALS-THREE-LAYER] Type-3: `delta.cpp` runs two accumulator
// updates per iteration, `epsilon.cpp` one.
#[test]
fn detects_type3_clone_in_cpp_fixture() -> Result<()> {
    let json = run_min_nodes(TYPE3_FIXTURE, TYPE3_MIN_NODES)?;
    assert_eq!(
        files_analysed(&json)?,
        TYPE2_EXPECTED_FILES_ANALYSED,
        "the cpp-type3 fixture is a two-file pair"
    );
    let clusters = report_clusters(&json)?;
    let cluster = require_cluster_spanning(&clusters, TYPE3_FIRST, TYPE3_SECOND)?;
    assert_type3_signals(&fixture(TYPE3_FIXTURE), cluster, LANGUAGE_LABEL)
}

// Zero-false-positive guard: a chain of early returns against a structured
// binding loop over a map. Never paired.
#[test]
fn dissimilar_cpp_functions_across_files_stay_in_separate_clusters() -> Result<()> {
    let json = run_min_nodes(DISSIMILAR_FIXTURE, DISSIMILAR_MIN_NODES)?;
    assert_eq!(
        files_analysed(&json)?,
        TYPE2_EXPECTED_FILES_ANALYSED,
        "both C++ files must be analysed"
    );
    assert_every_cluster_single_file(&json, LANGUAGE_LABEL)
}

// [LANG-CAND-CPP] [LANG-CAND-C-PROTOTYPE] Two unrelated classes declare
// eight members each — constructor, destructor, pure virtuals, methods —
// with the same shapes. Member declarations are prototypes: the headers
// contribute nothing, while the checksum loop the two sources copied is
// the one cluster reported.
#[test]
fn cpp_member_declarations_are_scaffolding_and_the_copied_body_is_reported() -> Result<()> {
    let json = run_min_nodes(MEMBERS_FIXTURE, MEMBERS_MIN_NODES)?;
    assert_eq!(
        files_analysed(&json)?,
        MEMBERS_FILE_COUNT,
        "both headers and both sources must be analysed"
    );
    let clusters = report_clusters(&json)?;
    require_cluster_with_spans(
        &clusters,
        (MEMBERS_FIRST, MEMBERS_COPY),
        (MEMBERS_SECOND, MEMBERS_COPY),
    )?;
    for cluster in &clusters {
        for header in MEMBERS_HEADERS {
            assert!(
                !cluster_file_basenames(cluster).contains(header),
                "a class that only declares its members is scaffolding: {cluster:#}"
            );
        }
    }
    Ok(())
}

// [LANG-CAND-CPP-HEADER] `.h` goes to the grammar that reads it. A header
// holding a class is C++ and its copied method pairs with the `.hpp` that
// shares it; a header of plain C stays C.
#[test]
fn a_header_is_read_by_the_grammar_that_can_read_it() -> Result<()> {
    let (_scan_root, report) =
        run_with_args(ROUTING_FIXTURE, &[MIN_NODES_FLAG, ROUTING_MIN_NODES])?;
    assert_eq!(
        require_u64(&report, "/files_analysed", "report")?,
        ROUTING_FILE_COUNT,
        "every header must be analysed; report={report:#?}"
    );
    assert_eq!(file_language(&report, ROUTING_CPP_HEADER)?, LANGUAGE_ID);
    assert_eq!(file_language(&report, ROUTING_HPP_HEADER)?, LANGUAGE_ID);
    assert_eq!(file_language(&report, ROUTING_C_HEADER)?, C_LANGUAGE_ID);
    assert_eq!(
        file_language(&report, ROUTING_TIED_HEADER)?,
        C_LANGUAGE_ID,
        "a header both grammars misread equally stays C"
    );
    let clusters = require_array(&report, "/clusters", "report")?;
    require_cluster_with_spans(
        clusters,
        (ROUTING_CPP_HEADER, ROUTING_COPY),
        (ROUTING_HPP_HEADER, ROUTING_COPY),
    )?;
    for cluster in clusters {
        assert!(
            spans_in(cluster, ROUTING_C_HEADER).is_empty(),
            "the C header shares nothing with the C++ headers: {cluster:#}"
        );
    }
    Ok(())
}

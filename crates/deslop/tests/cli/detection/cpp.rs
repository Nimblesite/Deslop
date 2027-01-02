//! [LANG-CAND-CPP] C++ goes through the same CLI as every language, on the
//! kind tables it shares with C.

use super::c::{require_cluster_with_spans, spans_in};
use super::osprey_flavors::scan_capturing_stderr;
use super::*;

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

/// Eight lock guards copied into a second function: each file whole.
const GUARD_COPIES: [(&str, u64, u64); COPIES] = [("billing.cpp", 1, 10), ("telemetry.cpp", 1, 10)];

// [LANG-CAND-CPP-PROTOTYPE] Inside a function body `LockGuard guard(mutex);`
// builds an object. The grammar spells it like a prototype, but it is the same
// code as `LockGuard guard{mutex};`, the control, and is reported the same way.
#[test]
fn cpp_objects_built_in_a_body_are_not_prototypes() -> Result<()> {
    let case = |folder, why| Copied {
        folder,
        min_nodes: MIN_NODES_VALUE,
        occurrences: GUARD_COPIES,
        why,
    };
    assert_copies_reported(
        "cpp-guarded-update",
        &[
            case("braced", "objects built with braces are statements"),
            case(
                "copied",
                "objects built with parentheses are statements too",
            ),
        ],
    )
}

const MACROS_FIXTURE: &str = "cpp-macros";
/// Both macro-marked headers: one leaves broken nodes, one reads cleanly as
/// a function without parameters. Path order.
const MISREAD_HEADERS: [&str; 2] = ["exported_class.hpp", "exported_struct.hpp"];
/// The renamed copy neither of whose class lines carries a macro.
const READABLE_COPY: [&str; 2] = ["counter.hpp", "gauge.hpp"];
const MACROS_FILE_COUNT: u64 = 4;
const MISREAD_HEADLINE: &str = "2 files only partly read";
const MISREAD_WARNING: &str = "Duplicates in them may be missing or wrong.";

// [LANG-CAND-CPP-MISREAD] gh #740: a macro makes the grammar misread a class,
// so every report warns and names the files, still counts them as analysed,
// and still reports the copy it can read.
#[test]
fn cpp_files_with_macros_are_named_in_every_report() -> Result<()> {
    let (tmp, root) = seeded_fixture_root(MACROS_FIXTURE)?;
    for pass in ["cold", "warm"] {
        let (stderr, out) = scan_capturing_stderr(&root, tmp.path())?;
        let json = fs::read_to_string(&out.json)?;
        let report: Value = serde_json::from_str(&json)?;
        assert_eq!(files_analysed(&json)?, MACROS_FILE_COUNT, "{pass}");
        assert_eq!(
            *field(&report, "files_misread"),
            serde_json::json!(MISREAD_HEADERS),
            "{pass}: exactly the macro-marked headers, in path order"
        );
        let clusters = report_clusters(&json)?;
        let _copy = require_cluster_spanning(&clusters, READABLE_COPY[0], READABLE_COPY[1])?;
        assert_contains(&stderr, MISREAD_HEADLINE, pass);
        for rendered in [
            stderr,
            fs::read_to_string(&out.txt)?,
            fs::read_to_string(&out.html)?,
        ] {
            assert_contains(&rendered, MISREAD_WARNING, pass);
            for header in MISREAD_HEADERS {
                assert_contains(&rendered, header, pass);
            }
        }
    }
    Ok(())
}

// [LANG-CAND-CPP-MISREAD] Ordinary C++ carries no warning in any report.
#[test]
fn cpp_files_without_macros_carry_no_warning() -> Result<()> {
    let (tmp, root) = seeded_fixture_root(MEMBERS_FIXTURE)?;
    let (stderr, out) = scan_capturing_stderr(&root, tmp.path())?;
    let report: Value = serde_json::from_str(&fs::read_to_string(&out.json)?)?;
    assert_eq!(*field(&report, "files_misread"), serde_json::json!([]));
    for rendered in [
        stderr,
        fs::read_to_string(&out.txt)?,
        fs::read_to_string(&out.html)?,
    ] {
        assert!(
            !rendered.contains(MISREAD_WARNING),
            "no warning belongs here: {rendered}"
        );
    }
    Ok(())
}

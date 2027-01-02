//! [LANG-CAND-JAVA] Java goes through the same CLI as every language.

use super::*;

const PROLOGUE_FIXTURE: &str = "java-prologue-false-positive";
const PROLOGUE_MIN_NODES: &str = "15";
const PROLOGUE_FILE_COUNT: u64 = 6;
const PROLOGUE_MIN_ANALYSED_LOC: u64 = 75;
const OVERRIDE_FIXTURE: &str = "java-polymorphic-override";
const OVERRIDE_MIN_NODES: &str = "8";
const OVERRIDE_INTERFACE: &str = "Transport.java";
const OVERRIDE_HTTP: &str = "HttpTransport.java";
const OVERRIDE_GRPC: &str = "GrpcTransport.java";
const UPDATE_OP_FIXTURE: &str = "java-update-operator";
const UPDATE_OP_MIN_NODES: &str = "8";
const UPDATE_OP_INC: &str = "Increment.java";
const UPDATE_OP_INC_COPY: &str = "IncrementCopy.java";
const UPDATE_OP_DEC: &str = "Decrement.java";
const UPDATE_OP_LINE: u64 = 7;
const INTERFACES_FIXTURE: &str = "java-interface-methods";
const INTERFACES_MIN_NODES: &str = "8";
const INTERFACES_FILE_COUNT: u64 = 4;
const INTERFACE_CODEC: &str = "MetricCodec.java";
const INTERFACE_PLANNER: &str = "RoutePlanner.java";
const INTERFACE_DEFAULT_FIXTURE: &str = "java-interface-default";
const INTERFACE_DEFAULT_FIRST: &str = "MetricDefault.java";
const INTERFACE_DEFAULT_SECOND: &str = "RouteDefault.java";
const ACCESSORS_FIXTURE: &str = "java-accessors";
const ACCESSORS_MIN_NODES: &str = "8";
const ACCESSORS_LOGIC_FIXTURE: &str = "java-accessors-with-logic";
const ACCESSORS_LOGIC_LEFT: &str = "LeftOrder.java";
const ACCESSORS_LOGIC_RIGHT: &str = "RightInvoice.java";
const ACCESSORS_COMPUTED_FIXTURE: &str = "java-accessors-non-scaffold";
const ACCESSORS_COMPUTED_LEFT: &str = "AlphaPolicy.java";
const ACCESSORS_COMPUTED_RIGHT: &str = "BetaPolicy.java";

// [LANG-CAND-JAVA] [PIPELINE-BOILERPLATE-FILTER] Six files share the same
// `package` and `import` block with divergent bodies: zero clusters.
#[test]
fn java_package_and_import_prologue_never_becomes_a_cluster() -> Result<()> {
    assert_prologue_zero_clusters(
        PROLOGUE_FIXTURE,
        PROLOGUE_MIN_NODES,
        PROLOGUE_FILE_COUNT,
        PROLOGUE_MIN_ANALYSED_LOC,
        "java prologue",
    )
}

/// Runs `fixture` at `min_nodes`, asserts a cluster spans `first` and
/// `second` with `expected_kind`, and returns `(report, clusters)`.
pub(super) fn assert_pair_kind(
    fixture: &str,
    min_nodes: &str,
    first: &str,
    second: &str,
    expected_kind: &str,
    context: &str,
) -> Result<(Value, Vec<Value>)> {
    let (_scan_root, report) = run_with_args(fixture, &[MIN_NODES_FLAG, min_nodes])?;
    let clusters = require_array(&report, "/clusters", "report")?.clone();
    let cluster = require_cluster_spanning(&clusters, first, second)?;
    assert_eq!(
        cluster.get("kind").and_then(Value::as_str),
        Some(expected_kind),
        "{context}: {cluster:#}"
    );
    assert!(
        require_u64(&report, "/metrics/duplicated_loc", "report")? > 0,
        "{context}: reported clone must contribute duplicated LOC: {report:#}"
    );
    Ok((report, clusters))
}

// [LANG-CAND-JAVA] [CLONE-NOISE-POLYMORPHIC-CONTRACT] [CLONE-NOISE-SIGNATURE-ONLY]
// Distinct `@Override` implementations of `Transport.dispatch` never cluster
// (nor with the bodyless interface declaration), while a genuinely copied
// `@Override toString` body still surfaces.
#[test]
fn java_distinct_overrides_stay_hidden_while_copied_override_surfaces() -> Result<()> {
    let (_report, clusters) = assert_pair_kind(
        OVERRIDE_FIXTURE,
        OVERRIDE_MIN_NODES,
        OVERRIDE_HTTP,
        OVERRIDE_GRPC,
        "identical",
        "the copied @Override toString body must publish as identical",
    )?;
    for cluster in &clusters {
        assert!(
            !cluster_file_basenames(cluster).contains(OVERRIDE_INTERFACE),
            "bodyless interface signature must never anchor a cluster: {cluster:#}"
        );
    }
    assert_eq!(
        clusters.len(),
        1,
        "only the copied @Override body should publish, not distinct dispatch overrides: {clusters:#?}"
    );
    Ok(())
}

/// True when `cluster` holds an occurrence in `file` covering `line`.
fn covers_line_in_file(cluster: &Value, file: &str, line: u64) -> bool {
    occurrences_in(cluster, file).iter().any(|occurrence| {
        let (start, end) = occurrence_line_span(occurrence);
        start <= line && line <= end
    })
}

// [PIPELINE-NORMALIZE-AST-OPERATOR] Java's `update_expression` carries no
// operator field in `tree-sitter-java`; `cursor++` and `cursor--` on line 7
// must keep distinct operator leaves (never pairing Decrement with Increment
// on that loop as identical/nearly_identical), while the renamed `offset++`
// positive control still matches across line 7.
#[test]
fn java_increment_and_decrement_never_report_as_identical() -> Result<()> {
    let json = run_min_nodes(UPDATE_OP_FIXTURE, UPDATE_OP_MIN_NODES)?;
    let clusters = report_clusters(&json)?;
    let positive = require_cluster_spanning(&clusters, UPDATE_OP_INC, UPDATE_OP_INC_COPY)?;
    assert!(
        covers_line_in_file(positive, UPDATE_OP_INC, UPDATE_OP_LINE)
            && covers_line_in_file(positive, UPDATE_OP_INC_COPY, UPDATE_OP_LINE),
        "positive control must span the cursor++/offset++ loop on line {UPDATE_OP_LINE}: {positive:#}"
    );
    assert_eq!(
        positive.get("kind").and_then(Value::as_str),
        Some("nearly_identical"),
        "renamed cursor++ vs offset++ positive control must match: {positive:#}"
    );
    for cluster in &clusters {
        if covers_line_in_file(cluster, UPDATE_OP_DEC, UPDATE_OP_LINE)
            && covers_line_in_file(cluster, UPDATE_OP_INC, UPDATE_OP_LINE)
        {
            assert_ne!(
                cluster.get("kind").and_then(Value::as_str),
                Some("identical"),
                "cursor++ vs cursor-- must never collapse to identical: {cluster:#}"
            );
            assert_ne!(
                cluster.get("kind").and_then(Value::as_str),
                Some("nearly_identical"),
                "cursor++ vs cursor-- must never collapse to nearly_identical: {cluster:#}"
            );
        }
    }
    Ok(())
}

/// Runs `fixture` at `min_nodes`, asserts `expected_files` were analysed and
/// zero actionable clusters were counted, and returns the parsed report.
pub(super) fn assert_zero_actionable_clusters(
    fixture: &str,
    min_nodes: &str,
    expected_files: u64,
    context: &str,
) -> Result<Value> {
    let (_scan_root, report) = run_with_args(fixture, &[MIN_NODES_FLAG, min_nodes])?;
    assert_eq!(
        require_u64(&report, "/files_analysed", "report")?,
        expected_files,
        "{context}: all files must be analysed: {report:#?}"
    );
    assert_eq!(
        require_u64(&report, "/metrics/clusters_total", "report")?,
        0,
        "{context}: must count zero actionable clusters: {report:#?}"
    );
    Ok(report)
}

// [LANG-CAND-JAVA] [CLONE-NOISE-POLYMORPHIC-CONTRACT] Two unrelated Java
// interfaces with matching bodiless method shapes (`MetricCodec` vs
// `RoutePlanner`) and two distinct `@Override` implementations of
// `MetricCodec` (`BinaryMetricCodec` vs `JsonMetricCodec`) must produce zero
// actionable clusters and zero occurrences on either interface while all four
// files are analysed.
#[test]
fn java_interfaces_and_distinct_implementations_produce_no_clusters() -> Result<()> {
    let report = assert_zero_actionable_clusters(
        INTERFACES_FIXTURE,
        INTERFACES_MIN_NODES,
        INTERFACES_FILE_COUNT,
        "bodiless Java interfaces and distinct @Override bodies",
    )?;
    assert_eq!(
        require_u64(&report, "/metrics/duplicated_loc", "report")?,
        0,
        "bodiless interfaces and distinct @Override bodies must count zero duplicated lines: {report:#?}"
    );
    for cluster in require_array(&report, "/clusters", "report")? {
        let files = cluster_file_basenames(cluster);
        assert!(
            !files.contains(INTERFACE_CODEC) && !files.contains(INTERFACE_PLANNER),
            "bodiless interface must never appear in any cluster: {cluster:#}"
        );
        assert_eq!(
            cluster.get("kind").and_then(Value::as_str),
            Some("structural_only"),
            "distinct @Override bodies must never produce an actionable cluster: {cluster:#}"
        );
    }
    Ok(())
}

// [LANG-CAND-JAVA] Positive control for interface prototype filtering:
// interfaces carrying a copied `default` method body must still be reported.
#[test]
fn java_interface_default_method_copies_still_report() -> Result<()> {
    drop(assert_pair_kind(
        INTERFACE_DEFAULT_FIXTURE,
        INTERFACES_MIN_NODES,
        INTERFACE_DEFAULT_FIRST,
        INTERFACE_DEFAULT_SECOND,
        "nearly_identical",
        "copied interface default method body must report as nearly_identical",
    )?);
    Ok(())
}

// [LANG-CAND-JAVA] [CLONE-NOISE-PHP-ACCESSORS] Two distinct Java value classes
// consisting solely of fields, parameter-storing constructors and field
// getters/setters must not surface as duplicates.
#[test]
fn java_value_class_accessors_are_not_clones() -> Result<()> {
    let (_scan_root, report) =
        run_with_args(ACCESSORS_FIXTURE, &[MIN_NODES_FLAG, ACCESSORS_MIN_NODES])?;
    assert_eq!(
        require_u64(&report, "/files_analysed", "report")?,
        TYPE2_EXPECTED_FILES_ANALYSED,
        "both Java value-class files must be analysed: {report:#?}"
    );
    assert!(
        require_array(&report, "/clusters", "report")?.is_empty(),
        "distinct POJO field/getter/setter scaffolding must stay suppressed: {report:#?}"
    );
    Ok(())
}

// [LANG-CAND-JAVA] [CLONE-NOISE-PHP-ACCESSORS] Positive controls: renamed
// classes whose constructors hold calculation/clamping logic, or whose fields
// use computed initialisers (arithmetic/ternary) and methods return parameters,
// must stay reported as clones rather than suppressed as value-class accessors.
#[test]
fn java_constructors_holding_logic_are_still_clones() -> Result<()> {
    for (fixture, first, second, context) in [
        (
            ACCESSORS_LOGIC_FIXTURE,
            ACCESSORS_LOGIC_LEFT,
            ACCESSORS_LOGIC_RIGHT,
            "renamed constructors holding copied logic must stay reported as nearly_identical",
        ),
        (
            ACCESSORS_COMPUTED_FIXTURE,
            ACCESSORS_COMPUTED_LEFT,
            ACCESSORS_COMPUTED_RIGHT,
            "computed field initialisers and param-returning methods must stay reported",
        ),
    ] {
        drop(assert_pair_kind(
            fixture,
            ACCESSORS_MIN_NODES,
            first,
            second,
            "nearly_identical",
            context,
        )?);
    }
    Ok(())
}

/// Six one-line mutators copied into a second class with the class and the
/// parameter renamed: rows 1-32 of each file, whole.
const MUTATOR_COPIES: [(&str, u64, u64); COPIES] = [("Ledger.java", 1, 32), ("Meter.java", 1, 32)];

// [LANG-CAND-JAVA] [CLONE-NOISE-PHP-ACCESSORS] `this.total += amount` computes;
// only `this.total = amount` stores. The `called` control differs from `copied`
// by one call per mutator, and both are the same copy.
#[test]
fn java_compound_assignments_are_logic_and_their_copy_is_reported() -> Result<()> {
    let case = |folder, why| Copied {
        folder,
        min_nodes: MIN_NODES_VALUE,
        occurrences: MUTATOR_COPIES,
        why,
    };
    assert_copies_reported(
        "java-compound-mutators",
        &[
            case("called", "mutators that call a function are logic"),
            case("copied", "mutators that add, scale or mask are logic too"),
        ],
    )
}

const CONCAT_ASSERT_FIXTURE: &str = "java-concat-assertion";
const CONCAT_ASSERT_COPY_FIXTURE: &str = "java-concat-assertion-copy";
const CONCAT_ASSERT_EXPR_FIXTURE: &str = "java-concat-assertion-expr";
const CONCAT_ASSERT_MIN_NODES: &str = "30";

// [LANG-CAND-JAVA] [CLONE-NOISE-LITERAL-VARIATION-CALLS] Multi-line `+`-joined
// plain string literals in `assertEquals("<table>\n" + ..., out)` vs
// `assertEquals("<html>\n" + ..., rendered)` are differing literal payloads,
// and the bound adapter call feeding the assertion may differ in callee and
// arity. A copy with the same concatenated string, or a chain mixing an
// identifier expression, must stay reported.
#[test]
fn java_concatenated_string_assertions_filter_distinct_payloads_but_keep_copies() -> Result<()> {
    drop(assert_zero_actionable_clusters(
        CONCAT_ASSERT_FIXTURE,
        CONCAT_ASSERT_MIN_NODES,
        TYPE2_EXPECTED_FILES_ANALYSED,
        "distinct multi-line string assertions",
    )?);
    drop(assert_pair_kind(
        CONCAT_ASSERT_COPY_FIXTURE,
        CONCAT_ASSERT_MIN_NODES,
        "FirstTableTest.java",
        "SecondTableTest.java",
        "nearly_identical",
        "identical concatenated expected string with renamed variables is a real copy",
    )?);
    let (_expr_root, expr_report) = run_with_args(
        CONCAT_ASSERT_EXPR_FIXTURE,
        &[MIN_NODES_FLAG, CONCAT_ASSERT_MIN_NODES],
    )?;
    let expr_clusters = require_array(&expr_report, "/clusters", "report")?;
    let _expr_cluster = require_cluster_spanning(
        expr_clusters,
        "FirstDynamicTest.java",
        "SecondDynamicTest.java",
    )?;
    Ok(())
}

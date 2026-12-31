//! [LANG-CAND-JAVA] Java goes through the same CLI as every language.

use super::*;

const SMALL_FIXTURE: &str = "java-small";
const SMALL_MIN_NODES: &str = "10";
const SMALL_FIRST: &str = "Alpha.java";
const SMALL_SECOND: &str = "Beta.java";
const PACKAGE_ROW: u64 = 1;
const TYPE3_FIXTURE: &str = "java-type3";
const TYPE3_MIN_NODES: &str = "8";
const TYPE3_FIRST: &str = "Delta.java";
const TYPE3_SECOND: &str = "Epsilon.java";
const DISSIMILAR_FIXTURE: &str = "java-dissimilar-functions";
const DISSIMILAR_MIN_NODES: &str = "8";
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
const LANGUAGE_LABEL: &str = "Java";
const LANGUAGE_ID: &str = "java";

// [LANG-CAND-JAVA] [PIPELINE-FINGERPRINT-MERKLE-ROOT] Type-2 rename and
// primitive-width swap (`long` vs `int`) across packaged classes; the
// mandated `package` line is never claimed by any occurrence.
#[test]
fn detects_type2_clone_in_java_fixture() -> Result<()> {
    let cluster = assert_type2_language(
        SMALL_FIXTURE,
        SMALL_MIN_NODES,
        SMALL_FIRST,
        SMALL_SECOND,
        LANGUAGE_ID,
    )?;
    for occurrence in require_array(&cluster, "/occurrences", "Java Type-2 cluster")? {
        let (start, _end) = occurrence_line_span(occurrence);
        assert!(
            start > PACKAGE_ROW,
            "Java occurrence must not claim the mandated package header: {occurrence}"
        );
    }
    Ok(())
}

// [FUSED-SIGNALS-THREE-LAYER] Type-3 near-miss: `Delta.java` performs an
// extra accumulator update per loop iteration.
#[test]
fn detects_type3_clone_in_java_fixture() -> Result<()> {
    assert_type3_pair(
        TYPE3_FIXTURE,
        TYPE3_MIN_NODES,
        TYPE3_FIRST,
        TYPE3_SECOND,
        LANGUAGE_LABEL,
    )
}

// Zero-false-positive guard for unrelated Java methods across files.
#[test]
fn dissimilar_java_functions_stay_in_separate_clusters() -> Result<()> {
    let json = run_min_nodes(DISSIMILAR_FIXTURE, DISSIMILAR_MIN_NODES)?;
    assert_every_cluster_single_file(&json, LANGUAGE_LABEL)
}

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

// [LANG-CAND-JAVA] [CLONE-NOISE-POLYMORPHIC-CONTRACT] [CLONE-NOISE-SIGNATURE-ONLY]
// Distinct `@Override` implementations of `Transport.dispatch` never cluster
// (nor with the bodyless interface declaration), while a genuinely copied
// `@Override toString` body still surfaces.
#[test]
fn java_distinct_overrides_stay_hidden_while_copied_override_surfaces() -> Result<()> {
    let json = run_min_nodes(OVERRIDE_FIXTURE, OVERRIDE_MIN_NODES)?;
    let clusters = report_clusters(&json)?;
    let copied = require_cluster_spanning(&clusters, OVERRIDE_HTTP, OVERRIDE_GRPC)?;
    assert_eq!(
        copied.get("kind").and_then(Value::as_str),
        Some("identical"),
        "the copied @Override toString body must publish as identical: {copied:#}"
    );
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

// [LANG-CAND-JAVA] [CLONE-NOISE-POLYMORPHIC-CONTRACT] Two unrelated Java
// interfaces with matching bodiless method shapes (`MetricCodec` vs
// `RoutePlanner`) and two distinct `@Override` implementations of
// `MetricCodec` (`BinaryMetricCodec` vs `JsonMetricCodec`) must produce zero
// actionable clusters and zero occurrences on either interface while all four
// files are analysed.
#[test]
fn java_interfaces_and_distinct_implementations_produce_no_clusters() -> Result<()> {
    let (_scan_root, report) =
        run_with_args(INTERFACES_FIXTURE, &[MIN_NODES_FLAG, INTERFACES_MIN_NODES])?;
    assert_eq!(
        require_u64(&report, "/files_analysed", "report")?,
        INTERFACES_FILE_COUNT,
        "all four Java interface/implementation files must be analysed: {report:#?}"
    );
    assert_eq!(
        require_u64(&report, "/metrics/clusters_total", "report")?,
        0,
        "bodiless interfaces and distinct @Override bodies must count zero clusters: {report:#?}"
    );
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
    let json = run_min_nodes(INTERFACE_DEFAULT_FIXTURE, INTERFACES_MIN_NODES)?;
    let clusters = report_clusters(&json)?;
    let cluster =
        require_cluster_spanning(&clusters, INTERFACE_DEFAULT_FIRST, INTERFACE_DEFAULT_SECOND)?;
    assert_eq!(
        cluster.get("kind").and_then(Value::as_str),
        Some("nearly_identical"),
        "copied interface default method body must report as nearly_identical: {cluster:#}"
    );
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

// [LANG-CAND-JAVA] [CLONE-NOISE-PHP-ACCESSORS] Positive control: renamed
// constructors and getters holding real calculation/clamping logic must still
// report as clones.
#[test]
fn java_constructors_holding_logic_are_still_clones() -> Result<()> {
    let (_scan_root, report) = run_with_args(
        ACCESSORS_LOGIC_FIXTURE,
        &[MIN_NODES_FLAG, ACCESSORS_MIN_NODES],
    )?;
    let clusters = require_array(&report, "/clusters", "report")?;
    let cluster = require_cluster_spanning(clusters, ACCESSORS_LOGIC_LEFT, ACCESSORS_LOGIC_RIGHT)?;
    assert_eq!(
        cluster.get("kind").and_then(Value::as_str),
        Some("nearly_identical"),
        "renamed constructors holding copied logic must stay reported as nearly_identical: {cluster:#}"
    );
    assert!(
        require_u64(&report, "/metrics/duplicated_loc", "report")? > 0,
        "copied constructor logic must contribute duplicated LOC: {report:#}"
    );
    Ok(())
}

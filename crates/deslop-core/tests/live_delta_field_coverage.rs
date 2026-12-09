//! [LIVE-DELTA] — every user-visible field of a cluster is part of
//! "this cluster changed".
//!
//! `ReportDelta::between` classifies a cluster whose id survived as
//! *updated* only when its payload differs, and the comparison used to
//! be a hand-written list of fields. The list had drifted: `bucket`,
//! `category`, `occurrences_total`, `occurrences_truncated`,
//! `intersects_diff` and `is_newly_introduced` were missing from it, so
//! were `agreement`, `rename_consistency` and `literal_fraction`, and
//! so were each occurrence's `start_line`, `end_line` and `in_diff`. A
//! cluster could change bucket, be re-categorised as data, gain a diff
//! tag or move to different lines and the delta would say nothing —
//! every live subscriber then renders the previous generation's answer
//! indefinitely, because a second identical generation produces no
//! delta either.
//!
//! This suite does not enumerate the fields either, and that is the
//! point: it reads the wire form of a rendered cluster, mutates **one
//! JSON leaf at a time**, and requires the delta to notice. A field
//! added to `docs/models/live-ipc.td` tomorrow is covered by this test
//! tomorrow, with nobody remembering to come back here.

use deslop_core::{
    report::{Report, ReportCluster},
    report_fixtures::{fixture_cluster, fixture_occurrence, fixture_report},
    DeltaBaseline, ReportDelta,
};
use serde_json::{Map, Number, Value};

/// The cluster id both generations carry, so every mutation is judged
/// as an *update* rather than an add plus a remove.
const CLUSTER_ID: &str = "c0ffee00c0ffee00";

/// The two occurrence paths of the fixture clone.
const OCCURRENCE_PATHS: [&str; 2] = ["src/alpha.rs", "src/beta.rs"];

/// The wire pointer to the cluster's identity. `ReportDelta` keys on it
/// rather than comparing it, so changing it does not describe an
/// updated cluster — it describes a different one. Asserted below as
/// the add-plus-remove it actually is, never skipped.
const IDENTITY_POINTER: &str = "/id";

/// What [`mutate_leaf`] appends to a string, so the id an identity
/// mutation produces is predictable rather than merely different.
const STRING_MUTATION_SUFFIX: &str = "-changed";

/// [CLONE-KIND-LABELS] Leaves drawn from a closed vocabulary, paired
/// with another member of it. A suffixed string is not a member, so the
/// wire would refuse the mutation and the leaf would die unasserted
/// instead of being proven covered. The fixture kind is the near-copy
/// kind, so the byte-identical kind is the differing member.
const CLOSED_VOCABULARY_LEAVES: [(&str, &str); 1] = [("/kind", "identical")];

/// The rendered cluster every mutation starts from. Its optional wire
/// fields are answered rather than omitted, so `intersects_diff`,
/// `is_newly_introduced` and each occurrence's `in_diff` are leaves the
/// walk below can actually reach.
fn baseline_cluster() -> ReportCluster {
    let mut cluster = fixture_cluster(
        CLUSTER_ID,
        OCCURRENCE_PATHS
            .iter()
            .map(|path| {
                let mut occurrence = fixture_occurrence(path, 0, 64);
                occurrence.start_line = 1;
                occurrence.end_line = 8;
                occurrence.in_diff = Some(false);
                occurrence
            })
            .collect(),
    );
    cluster.intersects_diff = Some(false);
    cluster.is_newly_introduced = Some(false);
    cluster
}

/// A report carrying exactly `cluster`.
fn report_of(cluster: ReportCluster) -> Report {
    fixture_report(vec![cluster])
}

/// A value of the same JSON type as `value` that differs from it.
/// Returns `None` for a leaf with no distinguishable alternative, which
/// only `null` is — and the baseline answers every optional field so no
/// reachable leaf is `null`.
fn mutate_leaf(value: &Value) -> Option<Value> {
    match value {
        Value::Bool(flag) => Some(Value::Bool(!flag)),
        Value::Number(number) => mutate_number(number).map(Value::Number),
        Value::String(text) => Some(Value::String(format!("{text}{STRING_MUTATION_SUFFIX}"))),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

/// A different number carrying the same representation as `number`.
///
/// JSON has one number type; the wire model does not. A count
/// deserialises into an unsigned integer and a signal into a float, so
/// widening every number through `as_f64` handed `canonical_node_count`
/// the value `5.0` — which serde refuses, because a `u64` field cannot
/// take a fractional literal. `replace_at` promises a value *of the
/// same type*, and for integers it was not keeping that promise. The
/// cost was not one noisy failure: `canonical_node_count` sorts second
/// in the wire object, so the walk died there and every leaf after it
/// went unasserted.
fn mutate_number(number: &Number) -> Option<Number> {
    match (number.as_u64(), number.as_i64()) {
        (Some(count), _) => Some(Number::from(count.saturating_add(1))),
        (_, Some(signed)) => Some(Number::from(signed.saturating_add(1))),
        _ => number
            .as_f64()
            .map(|numeric| numeric + 1.0)
            .and_then(Number::from_f64),
    }
}

/// Every JSON-pointer path to a scalar leaf inside `value`.
fn leaf_pointers(value: &Value, prefix: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            for (name, child) in fields {
                leaf_pointers(child, &format!("{prefix}/{name}"), out);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                leaf_pointers(child, &format!("{prefix}/{index}"), out);
            }
        }
        _ => out.push(prefix.to_owned()),
    }
}

/// Every `(pointer, whole document with that one leaf changed)` pair.
fn leaf_mutations(document: &Value) -> Vec<(String, Value)> {
    let mut pointers: Vec<String> = Vec::new();
    leaf_pointers(document, "", &mut pointers);
    pointers
        .into_iter()
        .filter_map(|pointer| replace_at(document, &pointer).map(|next| (pointer, next)))
        .collect()
}

/// `document` with the leaf at `pointer` replaced by a different value
/// of the same type — another member for a closed-vocabulary leaf, a
/// same-typed mutation for every other leaf.
fn replace_at(document: &Value, pointer: &str) -> Option<Value> {
    let mut next = document.clone();
    let slot = next.pointer_mut(pointer)?;
    *slot = match closed_vocabulary_alternative(pointer, slot) {
        Some(other_member) => other_member,
        None => mutate_leaf(slot)?,
    };
    Some(next)
}

/// The other vocabulary member for a closed-vocabulary leaf, or `None`
/// for a free leaf. The member must differ from the baseline, or the
/// walk would judge an unchanged cluster and call the leaf covered.
fn closed_vocabulary_alternative(pointer: &str, current: &Value) -> Option<Value> {
    CLOSED_VOCABULARY_LEAVES
        .iter()
        .find(|(leaf, _)| *leaf == pointer)
        .map(|(_, other_member)| {
            assert_ne!(
                current.as_str(),
                Some(*other_member),
                "{pointer}: the alternative member must differ from the baseline"
            );
            Value::String((*other_member).to_owned())
        })
}

/// The cluster's wire form, as an object.
fn wire_form(cluster: &ReportCluster) -> Map<String, Value> {
    match serde_json::to_value(cluster) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

// Every scalar leaf of the rendered cluster — top level, inside
// `signals`, and inside each occurrence — makes the delta report the
// cluster updated. The pointer is named in every failure so the
// uncovered field is identified, not merely counted.
#[test]
fn changing_any_single_field_of_a_cluster_reports_it_updated() {
    let baseline = baseline_cluster();
    let previous = report_of(baseline.clone());
    let compact = DeltaBaseline::from_report(&previous);
    assert!(
        compact.is_some(),
        "baseline report must produce a compact delta baseline"
    );
    let Some(compact) = compact else {
        return;
    };
    let document = Value::Object(wire_form(&baseline));
    let mutations = leaf_mutations(&document);
    assert!(
        mutations.len() >= 20,
        "the walk must reach the whole rendered surface — every top-level \
         field and both occurrences. {count} leaves is too few to be \
         reading the real cluster: {document:#}",
        count = mutations.len(),
    );
    for (pointer, mutated) in mutations {
        let parsed = serde_json::from_value::<ReportCluster>(mutated.clone());
        assert!(
            parsed.is_ok(),
            "mutating {pointer} produced a cluster the wire cannot carry: {mutated:#}"
        );
        let Ok(changed) = parsed else { continue };
        let next = report_of(changed);
        for delta in [
            ReportDelta::between(Some((1, &previous)), 2, &next),
            ReportDelta::between_baseline(Some((1, &compact)), 2, &next),
        ] {
            match pointer.as_str() {
                IDENTITY_POINTER => assert_identity_change(&delta),
                _ => assert_payload_change(&pointer, &delta),
            }
        }
    }
}

/// The delta a payload change must produce: this same cluster, updated.
fn assert_payload_change(pointer: &str, delta: &ReportDelta) {
    assert_eq!(
        updated_ids(delta),
        vec![CLUSTER_ID],
        "{pointer} changed and the delta did not say so. A subscriber \
         told nothing keeps rendering the previous generation, and the \
         next identical generation produces no delta either, so the \
         stale view never heals: {delta:?}"
    );
    assert!(
        delta.clusters_added.is_empty() && delta.clusters_removed.is_empty(),
        "{pointer}: the id did not change, so this is an update and \
         neither an add nor a remove: {delta:?}"
    );
    assert!(
        !delta.is_empty(),
        "{pointer}: a non-empty delta must not report itself empty — \
         `is_empty` is what gates the `report/changed` notification"
    );
}

/// The delta an identity change must produce: the old cluster gone and
/// the renamed one added. Reporting it as an *update* would tell a
/// subscriber to patch a cluster it has never seen, leaving the real
/// one on screen for ever.
fn assert_identity_change(delta: &ReportDelta) {
    assert_eq!(
        delta.clusters_removed,
        vec![CLUSTER_ID.to_owned()],
        "the cluster the subscriber holds is gone and must be withdrawn \
         by id: {delta:?}"
    );
    assert_eq!(
        added_ids(delta),
        vec![format!("{CLUSTER_ID}{STRING_MUTATION_SUFFIX}")],
        "the renamed cluster is new to the subscriber and must arrive \
         whole, not as a patch: {delta:?}"
    );
    assert!(
        delta.clusters_updated.is_empty(),
        "an id is an identity, not a payload field: nothing was updated \
         here: {delta:?}"
    );
    assert!(
        !delta.is_empty(),
        "an add and a remove is a change, and `is_empty` gates the \
         `report/changed` notification: {delta:?}"
    );
}

/// The ids of the clusters `delta` reports as updated.
fn updated_ids(delta: &ReportDelta) -> Vec<&str> {
    delta
        .clusters_updated
        .iter()
        .map(|cluster| cluster.id.as_str())
        .collect()
}

/// The ids of the clusters `delta` reports as added.
fn added_ids(delta: &ReportDelta) -> Vec<String> {
    delta
        .clusters_added
        .iter()
        .map(|cluster| cluster.id.clone())
        .collect()
}

// The other side of the contract: an unchanged generation is silent, so
// the comparison above is not simply answering "different" to
// everything.
#[test]
fn an_unchanged_cluster_produces_no_delta_at_all() {
    let previous = report_of(baseline_cluster());
    let delta = ReportDelta::between(Some((1, &previous)), 2, &report_of(baseline_cluster()));
    assert!(
        delta.is_empty(),
        "re-rendering the same cluster is not a change; firing \
         `report/changed` on it would wake every subscriber for nothing: \
         {delta:?}"
    );
    assert!(
        delta.clusters_updated.is_empty(),
        "an identical cluster is not updated: {delta:?}"
    );
}

// [CONFIG-TUNING-DECLARED] Live readers receive the settings behind the latest figures.
#[test]
fn live_delta_carries_effective_routing_even_when_membership_is_unchanged() -> anyhow::Result<()> {
    const CONTENT_FLOOR: f64 = 0.8;
    let previous = report_of(baseline_cluster());
    let mut next = report_of(baseline_cluster());
    next.routing.nearly_identical_min_content = CONTENT_FLOOR;
    let delta = ReportDelta::between(Some((1, &previous)), 2, &next);
    let wire = serde_json::to_value(delta)?;
    assert_eq!(
        wire.get("routing"),
        Some(&serde_json::to_value(next.routing)?)
    );
    assert_eq!(wire.get("clusters_updated"), Some(&serde_json::json!([])));
    Ok(())
}

// Dropping an occurrence is a user-visible change even when every
// remaining field matches — the array length is part of the payload,
// and a scalar-leaf walk cannot reach it.
#[test]
fn losing_an_occurrence_reports_the_cluster_updated() {
    let previous = report_of(baseline_cluster());
    let mut shrunk = baseline_cluster();
    let _removed = shrunk.occurrences.pop();
    let delta = ReportDelta::between(Some((1, &previous)), 2, &report_of(shrunk));
    assert_eq!(
        delta
            .clusters_updated
            .iter()
            .map(|cluster| cluster.id.as_str())
            .collect::<Vec<_>>(),
        vec![CLUSTER_ID],
        "a cluster that lost half its occurrences changed: {delta:?}"
    );
}

//! HTML grouping by clone kind, and the diff facets.

use std::{collections::HashMap, fmt::Write as _, hash::Hash};

use crate::{
    buckets::ClusterKind,
    render::{html::write_cluster_card, html_snippets::SnippetLoader},
    report::ReportCluster,
    report_facts::{NOT_COUNTED_MARKER, kind_counts_toward_total},
};

/// Groups clusters by `key`, preserving mass order and first-seen group order.
pub(super) fn group_by_first_seen<'c, K, I>(
    clusters: I,
    key: impl Fn(&'c ReportCluster) -> K,
) -> Vec<(K, Vec<&'c ReportCluster>)>
where
    K: Copy + Eq + Hash,
    I: IntoIterator<Item = &'c ReportCluster>,
{
    let mut order = Vec::new();
    let mut groups: HashMap<K, Vec<&ReportCluster>> = HashMap::new();
    for cluster in clusters {
        groups
            .entry(key(cluster))
            .or_insert_with(|| {
                order.push(key(cluster));
                Vec::new()
            })
            .push(cluster);
    }
    order
        .into_iter()
        .filter_map(|group_key| groups.remove(&group_key).map(|items| (group_key, items)))
        .collect()
}

/// Opens one kind's collapsible expander: the CSS suffix the colour rule
/// keys on, the taxonomy tooltip, the title and the live group count.
/// A kind the total does not count carries the grey modifier class,
/// says so in words and starts collapsed, so a reader never wonders
/// whether its lines are in the headline ([METRICS-TOTAL-COUNTED]).
fn write_group_header(out: &mut String, kind: ClusterKind, groups: usize, counted: bool) {
    let labels = kind.labels();
    let (modifier, marker, open_attr) = if counted {
        ("", String::new(), " open")
    } else {
        (
            " clone-group--excluded",
            format!(" — {NOT_COUNTED_MARKER}"),
            "",
        )
    };
    write!(
        out,
        "<details class=\"clone-group clone-group--{suffix}{modifier}\"{open_attr}>\
         <summary title=\"{taxonomy}\">{title} — {groups} group(s){marker}</summary>",
        suffix = labels.css_suffix,
        taxonomy = labels.taxonomy,
        title = labels.title,
    )
    .unwrap_or_default();
}

/// Every kind with whether the total counts it: the kinds that count
/// first, then the rest, each run in the category display order
/// ([METRICS-TOTAL-COUNTED]). Shape-only never counts, so it stays last.
fn kinds_counted_first(total_includes: &[ClusterKind]) -> Vec<(ClusterKind, bool)> {
    let mut kinds: Vec<(ClusterKind, bool)> = ClusterKind::all()
        .into_iter()
        .map(|kind| (kind, kind_counts_toward_total(kind, total_includes)))
        .collect();
    kinds.sort_by_key(|(_, counted)| !counted);
    kinds
}

/// Writes one collapsible expander per clone kind present, in the
/// category display order — the order `ClusterKind::all()` lists them in,
/// which is the kind table in the taxonomy spec ([CLONE-KIND-LABELS]).
///
/// Categories are ordered by the strength of the relation, never by mass:
/// byte-identical code leads the report however light it is, and
/// shape-only information is always last, "below Similar, regardless of
/// its size or number of matches" ([CLONE-BUCKETS-STRUCTURAL-ONLY]).
/// Cards *within* a group keep their worst-first mass order
/// ([RANK-MASS-SUM]).
pub(super) fn write_bucket_groups<'c>(
    out: &mut String,
    clusters: impl IntoIterator<Item = &'c ReportCluster>,
    snippets: &mut SnippetLoader<'_>,
    total_includes: &[ClusterKind],
) {
    let grouped = group_by_first_seen(clusters, |cluster| cluster.kind);
    for (kind, counted) in kinds_counted_first(total_includes) {
        let Some((_, clusters)) = grouped.iter().find(|(present, _)| *present == kind) else {
            continue;
        };
        write_group_header(out, kind, clusters.len(), counted);
        for cluster in clusters {
            write_cluster_card(out, cluster, snippets);
        }
        out.push_str("</details>");
    }
}

/// One CSS-only diff facet.
struct FacetChip {
    /// CSS class shared by the input and label.
    input_class: &'static str,
    /// Human-readable facet label.
    label: &'static str,
    /// Selector hidden when this facet is disabled.
    hide_target: &'static str,
}

/// Returns diff facets only when both populations exist.
fn facet_chips(clusters: &[ReportCluster]) -> Vec<FacetChip> {
    let touched = clusters
        .iter()
        .any(|cluster| cluster.intersects_diff == Some(true));
    let untouched = clusters
        .iter()
        .any(|cluster| cluster.intersects_diff == Some(false));
    if !(touched && untouched) {
        return Vec::new();
    }
    vec![
        FacetChip {
            input_class: "facet-diff-touched",
            label: "Touched by diff",
            hide_target: ".cluster-card.in-diff",
        },
        FacetChip {
            input_class: "facet-diff-untouched",
            label: "Untouched by diff",
            hide_target: ".cluster-card:not(.in-diff)",
        },
    ]
}

/// Writes the diff facet controls.
pub(super) fn write_facet_controls(out: &mut String, clusters: &[ReportCluster]) {
    let chips = facet_chips(clusters);
    if chips.is_empty() {
        return;
    }
    for chip in &chips {
        write!(
            out,
            "<input type=\"checkbox\" id=\"{0}\" class=\"facet-input {0}\" checked>",
            chip.input_class
        )
        .unwrap_or_default();
    }
    out.push_str("<div class=\"facet-bar\"><span class=\"facet-bar__label\">Show:</span>");
    for chip in &chips {
        write!(
            out,
            "<label class=\"facet-chip\" for=\"{}\">{}</label>",
            chip.input_class, chip.label
        )
        .unwrap_or_default();
    }
    out.push_str("</div>");
}

/// Returns CSS for the active diff facets.
pub(super) fn facet_css(clusters: &[ReportCluster]) -> String {
    facet_chips(clusters).into_iter().fold(String::new(), |mut css, chip| {
        write!(css, ".{0}:not(:checked)~section {1}{{display:none;}}.{0}:checked~.facet-bar>[for={0}]{{background:var(--secondary-container);color:var(--on-secondary-container);}}", chip.input_class, chip.hide_target).unwrap_or_default();
        css
    })
}

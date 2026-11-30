//! [CLONE-KIND-FOLD] A stronger subset takes the noise verdict of the family
//! it was cut from.
//!
//! The fold publishes the near-copies inside a weaker family as their own
//! cluster. That cluster is a fragment of the family, so whatever the noise
//! filters decided about the family reaches it: a family a filter convicts,
//! or one that lies wholly inside a convicted cluster's occurrences, is the
//! idiom the filter recognised, and a piece of it is published only as the
//! copy the filter's escape hatch protects
//! ([CLONE-NOISE-VERBATIM-SUBGROUP-CROSS-FILE]).

use std::{collections::HashMap, hash::BuildHasher};

use super::{
    hidden::{log_hidden_cluster, noise_conviction},
    ReportCluster, ReportInputs,
};
use crate::{
    cluster::Cluster,
    cluster_filters::{escapes_as_copy, is_noise_pattern, NoiseFilter},
    fingerprint::Fingerprint,
    state::FileId,
};

/// Hides every visible stronger subset whose fold family is a convicted
/// idiom or a fragment of one.
pub(crate) fn hide_fragments_of_convicted_families<S: BuildHasher>(
    inputs: &ReportInputs<'_, S>,
    materialised: &mut [(ReportCluster, bool)],
) {
    let hidden_by_file = hidden_clones_by_file(inputs.clusters, materialised);
    for (cluster, (report, hidden)) in inputs.clusters.iter().zip(materialised.iter_mut()) {
        let Some(family) = cluster.fold_family.as_deref() else {
            continue;
        };
        if *hidden || !cluster.kind.is_clone() {
            continue;
        }
        let convicted = family_conviction(family, &hidden_by_file, inputs)
            .is_some_and(|filter| !escapes(cluster, filter, inputs));
        if convicted {
            *hidden = true;
            log_hidden_cluster(report, "stronger subset of a convicted family");
        }
    }
}

/// The filter that convicts `family`: its own, or that of a hidden clone
/// holding every one of its members.
fn family_conviction<S: BuildHasher>(
    family: &[Fingerprint],
    hidden_by_file: &HashMap<FileId, Vec<&Cluster>>,
    inputs: &ReportInputs<'_, S>,
) -> Option<NoiseFilter> {
    is_noise_pattern(
        family,
        inputs.sources,
        inputs.file_languages,
        inputs.parse_cache,
    )
    .or_else(|| {
        let first = family.first()?;
        hidden_by_file
            .get(&first.file_id)?
            .iter()
            .filter(|outer| family.iter().all(|member| holds(outer, member)))
            .find_map(|outer| noise_conviction(outer, inputs, inputs.parse_cache))
    })
}

/// Whether one of `outer`'s members covers `member`.
fn holds(outer: &Cluster, member: &Fingerprint) -> bool {
    outer.members.iter().any(|held| {
        held.file_id == member.file_id
            && held.byte_range.start <= member.byte_range.start
            && held.byte_range.end >= member.byte_range.end
    })
}

/// Whether `cluster` is the copy `filter`'s escape hatch protects.
fn escapes<S: BuildHasher>(
    cluster: &Cluster,
    filter: NoiseFilter,
    inputs: &ReportInputs<'_, S>,
) -> bool {
    escapes_as_copy(
        &cluster.members,
        inputs.sources,
        filter,
        inputs.file_languages,
        inputs.parse_cache,
    )
}

/// Hidden clones, listed under every file they name.
fn hidden_clones_by_file<'a>(
    clusters: &'a [Cluster],
    materialised: &[(ReportCluster, bool)],
) -> HashMap<FileId, Vec<&'a Cluster>> {
    let mut by_file: HashMap<FileId, Vec<&Cluster>> = HashMap::new();
    for (cluster, _) in clusters
        .iter()
        .zip(materialised)
        .filter(|(cluster, (_, hidden))| *hidden && cluster.kind.is_clone())
    {
        let mut files: Vec<FileId> = cluster
            .members
            .iter()
            .map(|member| member.file_id)
            .collect();
        files.sort_unstable();
        files.dedup();
        for file in files {
            by_file.entry(file).or_default().push(cluster);
        }
    }
    by_file
}

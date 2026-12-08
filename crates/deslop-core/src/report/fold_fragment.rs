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
    hidden::{log_hidden_cluster, noise_conviction, ConvictionState, MaterialisedCluster},
    ReportInputs,
};
use crate::{
    cluster::Cluster,
    cluster_filters::{escapes_as_copy, is_noise_pattern, NoiseFilter},
    fingerprint::Fingerprint,
    state::FileId,
};

/// One hidden clone alongside its precomputed noise conviction state.
type HiddenClone<'a> = (&'a Cluster, ConvictionState);

/// Hides every visible stronger subset one of whose fold families is a
/// convicted idiom or a fragment of one.
pub(crate) fn hide_fragments_of_convicted_families<S: BuildHasher>(
    inputs: &ReportInputs<'_, S>,
    materialised: &mut [MaterialisedCluster],
) {
    let hidden_by_file = hidden_clones_by_file(inputs.clusters, materialised);
    // The hidden-clone index and the shared families are fixed for this render.
    let mut verdicts = HashMap::new();
    for (cluster, (report, hidden, _)) in inputs.clusters.iter().zip(materialised.iter_mut()) {
        if *hidden || !cluster.kind.is_clone() {
            continue;
        }
        let convicted = cluster.fold_families.iter().any(|family| {
            verdicts
                .entry(std::sync::Arc::as_ptr(family))
                .or_insert_with(|| family_conviction(family, &hidden_by_file, inputs))
                .is_some_and(|filter| !escapes(cluster, filter, inputs))
        });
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
    hidden_by_file: &HashMap<FileId, Vec<HiddenClone<'_>>>,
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
            .filter(|(outer, _)| {
                family
                    .iter()
                    .all(|member| outer.members.iter().any(|held| held.covers(member)))
            })
            .find_map(|&(outer, known)| match known {
                ConvictionState::Evaluated(filter) => filter,
                ConvictionState::Unchecked => noise_conviction(outer, inputs, inputs.parse_cache),
            })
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

/// Hidden clones, listed under every file they name alongside any precomputed
/// noise conviction from `materialise_all`.
fn hidden_clones_by_file<'a>(
    clusters: &'a [Cluster],
    materialised: &[MaterialisedCluster],
) -> HashMap<FileId, Vec<HiddenClone<'a>>> {
    let mut by_file: HashMap<FileId, Vec<HiddenClone<'a>>> = HashMap::new();
    for (cluster, &(_, _, conviction)) in clusters
        .iter()
        .zip(materialised)
        .filter(|(cluster, (_, hidden, _))| *hidden && cluster.kind.is_clone())
    {
        for file in crate::cluster::file_set(&cluster.members) {
            by_file.entry(file).or_default().push((cluster, conviction));
        }
    }
    by_file
}

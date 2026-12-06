//! Shared inputs for black-box ranked-cluster construction tests.

use std::collections::HashMap;

use deslop_core::{
    ast::ByteRange,
    cluster::{build_ranked_fused_clusters, Cluster, ClusterBuildInputs},
    fingerprint::Fingerprint,
    pair::FusedCluster,
    report_fixtures::{UniformKind, FIXTURE_KIND},
    state::{FileId, FileRegistry},
};

/// Materialises fused components with no trees, embedding languages, or path
/// metadata beyond the source bytes supplied by the caller.
pub(crate) fn materialise(
    fingerprints: &[Fingerprint],
    fused_clusters: &[FusedCluster],
    sources: &HashMap<FileId, Vec<u8>>,
) -> Vec<Cluster> {
    build_ranked_fused_clusters(&ClusterBuildInputs {
        fingerprints,
        fused_clusters,
        trees: &[],
        sources,
        file_languages: &HashMap::new(),
        file_paths: &HashMap::new(),
        kinds: &UniformKind(FIXTURE_KIND),
    })
    .unwrap_or_else(|error| {
        assert!(
            error.to_string().is_empty(),
            "build_ranked_fused_clusters failed: {error}"
        );
        Vec::new()
    })
}

/// One cluster's member byte ranges, in published order — the view a
/// suite compares clusters through.
pub(crate) fn member_ranges(cluster: &Cluster) -> Vec<(usize, usize)> {
    cluster
        .members
        .iter()
        .map(|found| (found.byte_range.start, found.byte_range.end))
        .collect()
}

/// Builds a fingerprint whose digest and byte range vary by `index`.
pub(crate) fn indexed_fingerprint(
    file_id: FileId,
    index: usize,
    node_count: usize,
    stride: usize,
    span: usize,
) -> Fingerprint {
    Fingerprint {
        hash: [u8::try_from(index).unwrap_or_default(); 32],
        file_id,
        byte_range: ByteRange {
            start: index.saturating_mul(stride),
            end: index.saturating_mul(stride).saturating_add(span),
        },
        node_count,
    }
}

/// Builds a registry containing the canonical `alpha.ts` and `beta.ts` pair.
pub(crate) fn alpha_beta_registry() -> (FileRegistry, FileId, FileId) {
    let mut registry = FileRegistry::new();
    let alpha = registry.register("alpha.ts".into());
    let beta = registry.register("beta.ts".into());
    (registry, alpha, beta)
}

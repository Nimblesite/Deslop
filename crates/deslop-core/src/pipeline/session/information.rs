//! [CLONE-BUCKETS-STRUCTURAL-ONLY] Build informational findings separately from clones.

use std::{collections::HashMap, path::PathBuf, time::Instant};

use super::{
    super::{store::relative_path_key, verdicts::VerdictPass},
    StageLedger,
};
use crate::{
    buckets::ClusterKind,
    cluster::{build_ranked_fused_clusters_reusing, Cluster, ClusterBuildInputs, ClusterKindJudge},
    config::RoutingTuning,
    content::same_hash_group_may_be_structural_only,
    fingerprint::Fingerprint,
    overlap::endpoint_count_bound,
    pair::FusedCluster,
    pipeline::PipelineSession,
    state::FileId,
};

/// Restricts materialisation to one side of the clone/information boundary.
struct KindFilter<'a> {
    /// Shared pair measurement, including known rename evidence.
    judge: &'a dyn ClusterKindJudge,
    /// True for clones, false for informational matches.
    clones: bool,
}

/// A pair connects two distinct member indices.
const PAIR_ENDPOINTS: usize = 2;

/// [CLONE-BUCKETS-STRUCTURAL-ONLY-COUNT-BOUND] Candidate families that
/// still need a pair-kind verdict for informational output.
fn eligible_information(
    families: &[FusedCluster],
    fingerprints: &[Fingerprint],
    trees: &dyn crate::ast::TreeSource,
    sources: &HashMap<FileId, Vec<u8>>,
    languages: &HashMap<FileId, &'static str>,
    routing: RoutingTuning,
    carried: &dyn Fn(&FusedCluster) -> Option<bool>,
) -> Vec<FusedCluster> {
    let eligible: Vec<_> = families
        .iter()
        .filter(|family| {
            carried(family).unwrap_or_else(|| {
                may_have_information_pair(family, fingerprints, trees, sources, languages, routing)
            })
        })
        .cloned()
        .collect();
    tracing::info!(
        families = families.len(),
        eligible = eligible.len(),
        skipped = families.len().saturating_sub(eligible.len()),
        "informational count-bound workload"
    );
    eligible
}

/// Every classified shape-only pair must clear the configured overlap floor
/// and stay at or below `routing.shape_only_max_content`.
fn may_have_information_pair(
    family: &FusedCluster,
    fingerprints: &[Fingerprint],
    trees: &dyn crate::ast::TreeSource,
    sources: &HashMap<FileId, Vec<u8>>,
    languages: &HashMap<FileId, &'static str>,
    routing: RoutingTuning,
) -> bool {
    let Some(mut members) = family
        .members
        .iter()
        .map(|index| fingerprints.get(*index))
        .collect::<Option<Vec<_>>>()
    else {
        return true;
    };
    if same_shape_may_be_information(
        &members,
        trees,
        sources,
        languages,
        routing.shape_only_max_content,
    ) {
        return true;
    }
    members.sort_unstable_by_key(|found| found.node_count);
    members.windows(PAIR_ENDPOINTS).any(|pair| {
        matches!(pair, [left, right] if left.hash != right.hash && endpoint_count_bound(left, right) >= routing.nearly_identical_min_shape)
    })
}

/// Equal shape remains eligible only when some same-hash subgroup can still
/// have a pair with positional agreement `<= shape_only_max_content` (#566).
fn same_shape_may_be_information(
    members: &[&Fingerprint],
    trees: &dyn crate::ast::TreeSource,
    sources: &HashMap<FileId, Vec<u8>>,
    languages: &HashMap<FileId, &'static str>,
    shape_only_max_content: f64,
) -> bool {
    let Some((first, rest)) = members.split_first() else {
        return false;
    };
    if rest.iter().all(|member| member.hash == first.hash) {
        return same_hash_group_may_be_structural_only(
            members,
            trees,
            sources,
            languages,
            shape_only_max_content,
        );
    }
    let mut by_hash: HashMap<[u8; 32], Vec<&Fingerprint>> = HashMap::new();
    for &member in members {
        by_hash.entry(member.hash).or_default().push(member);
    }
    by_hash.into_values().any(|group| {
        group.len() >= PAIR_ENDPOINTS
            && same_hash_group_may_be_structural_only(
                &group,
                trees,
                sources,
                languages,
                shape_only_max_content,
            )
    })
}

impl KindFilter<'_> {
    /// Side of the clone / informational boundary this pass materialises.
    const fn side(&self) -> crate::buckets::GroupSide {
        if self.clones {
            crate::buckets::GroupSide::ClonesOnly
        } else {
            crate::buckets::GroupSide::InformationOnly
        }
    }
}

impl ClusterKindJudge for KindFilter<'_> {
    fn kind(&self, members: &[usize]) -> Option<ClusterKind> {
        self.judge
            .kind(members)
            .filter(|kind| kind.is_clone() == self.clones)
    }

    fn groups(&self, members: &[usize]) -> Vec<(Vec<usize>, ClusterKind)> {
        self.judge.groups_for(members, self.side())
    }

    fn groups_parallel(
        &self,
        members: &[usize],
    ) -> Result<Vec<(Vec<usize>, ClusterKind)>, crate::CoreError> {
        self.judge.groups_parallel_for(members, self.side())
    }

    fn span_kind(&self, left: &Fingerprint, right: &Fingerprint) -> Option<ClusterKind> {
        self.judge
            .span_kind(left, right)
            .filter(|kind| kind.is_clone() == self.clones)
    }
}

/// What the ranked build reads: every fingerprint, the admitted clone
/// components, the informational candidates and the trees.
#[derive(Clone, Copy)]
pub(super) struct RankedInputs<'a> {
    /// Every live fingerprint.
    pub(super) fingerprints: &'a [Fingerprint],
    /// Admitted clone components.
    pub(super) clones: &'a [FusedCluster],
    /// Informational candidate families.
    pub(super) information: &'a [FusedCluster],
    /// Every member's normalised tree.
    pub(super) trees: &'a dyn crate::ast::TreeSource,
}

impl PipelineSession {
    /// Informational shapes cannot displace real copies during overlap suppression.
    pub(super) fn ranked_clusters(
        &self,
        inputs: &RankedInputs<'_>,
        judge: &dyn ClusterKindJudge,
        ledger: &mut StageLedger,
        verdicts: &mut VerdictPass,
    ) -> Result<Vec<Cluster>, crate::CoreError> {
        let RankedInputs {
            fingerprints,
            clones,
            information,
            trees,
        } = *inputs;
        let paths = self.report_paths();
        let started = Instant::now();
        let mut findings = Vec::new();
        let mut folded = 0_usize;
        let eligible = eligible_information(
            information,
            fingerprints,
            trees,
            &self.sources,
            &self.file_languages,
            self.exclusion.routing(),
            &|family| verdicts.information(family, fingerprints),
        );
        verdicts.information_split(information, &eligible);
        for (fused_clusters, clones) in [(clones, true), (eligible.as_slice(), false)] {
            let kinds = KindFilter { judge, clones };
            let reuse = |fused: &FusedCluster| verdicts.fold(clones, fused, fingerprints);
            let build = build_ranked_fused_clusters_reusing(
                &ClusterBuildInputs {
                    fingerprints,
                    fused_clusters,
                    trees,
                    sources: &self.sources,
                    file_languages: &self.file_languages,
                    file_paths: &paths,
                    kinds: &kinds,
                },
                &reuse,
            )?;
            folded = folded.saturating_add(build.folded);
            verdicts.folded(clones, fused_clusters, build.folds);
            findings.extend(build.clusters);
        }
        ledger.record("ranked_build", folded, findings.len(), started);
        Ok(findings)
    }

    /// Stable relative paths are shared by clone and informational identities.
    fn report_paths(&self) -> HashMap<FileId, PathBuf> {
        self.live_paths
            .iter()
            .map(|(&file_id, path)| (file_id, relative_path_key(path, &self.root)))
            .collect()
    }
}

#[cfg(test)]
#[path = "information/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "information/exact_text_tests.rs"]
mod exact_text_tests;

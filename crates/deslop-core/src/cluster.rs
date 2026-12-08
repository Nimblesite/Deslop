//! Materialises admitted and informational groups ([PIPELINE-CLUSTER-EXACT]).

use std::{
    collections::{BTreeSet, HashMap},
    hash::BuildHasher,
    num::NonZeroUsize,
    path::PathBuf,
    sync::Arc,
};

use crate::{buckets::ClusterKind, fingerprint::Fingerprint, pair::FusedCluster, state::FileId};

/// Extends overlapping identical or nearly identical sibling views into
/// their copied run ([PIPELINE-CLUSTER-SUBSUME-STRADDLE]).
mod copied_runs;
/// The one view each file publishes for an overlapping run
/// ([PIPELINE-CLUSTER-EXACT-SCOPE]).
mod election;
/// Public cluster ids ([PIPELINE-DETERMINISM]).
mod identity;
/// Whether a view's width is matched by a copy
/// ([PIPELINE-CLUSTER-EXACT-SCOPE-MATCHED]).
mod matched;
/// The authored declaration an occurrence sits inside
/// ([PIPELINE-CLUSTER-EXACT-SCOPE]).
pub(crate) mod scope;
/// Cross-cluster subsumption ([PIPELINE-CLUSTER-SUBSUME]).
mod subsume;
use copied_runs::coalesce_copied_runs;
pub(crate) use copied_runs::run_fingerprint;
use election::collapse_overlapping_per_file;
pub use identity::encode_short_id;
use identity::{name_clusters, Unnamed};
use scope::DeclarationScopes;
use subsume::collapse_cross_cluster_overlap;
pub(crate) use subsume::{file_set, holds_shape_only};

/// Source occurrences with an established clone or informational relation.
#[derive(Debug, Clone)]
pub struct Cluster {
    /// Names this finding and no other ([PIPELINE-DETERMINISM]): the
    /// first 8 bytes, hex-encoded, of the digest [`identity`] derives
    /// from the members' shape, their paths, and the cluster's position
    /// rank among the clusters sharing both.
    pub id: String,
    /// Members of the cluster, in discovery order.
    pub members: Vec<Fingerprint>,
    /// Duplicated mass from [RANK-MASS-SUM]. Higher = more code to fix.
    pub mass: u64,
    /// The clone kind: the weakest pair classification between the
    /// canonical member and any other ([CLONE-KIND-FOLD]).
    pub kind: ClusterKind,
    /// The shape family this cluster was admitted out of, for the
    /// report's family-level noise verdict
    /// ([CLONE-NOISE-VERBATIM-SUBGROUP-FAMILY]).
    pub shape_family: Option<usize>,
    /// Every clone group of the same fold this cluster is a stronger
    /// subset of: a noise verdict on any of them reaches the subset cut
    /// from it ([CLONE-KIND-FOLD]).
    pub fold_families: Vec<Arc<[Fingerprint]>>,
}

/// Names the clone kind of one reportable cluster from its members'
/// flat-corpus indices, canonical member first ([CLONE-KIND-FOLD]). The
/// session implements it over the same pair measurement `pair/compare`
/// answers with; the build stays ignorant of how a kind is measured.
pub trait ClusterKindJudge: Sync {
    /// The weakest relation between `members[0]` and every other member.
    fn kind(&self, members: &[usize]) -> Option<ClusterKind>;

    /// [CLONE-KIND-FOLD] Separate unrelated members before counting or ranking.
    fn groups(&self, members: &[usize]) -> Vec<(Vec<usize>, ClusterKind)> {
        self.kind(members)
            .map(|kind| (members.to_vec(), kind))
            .into_iter()
            .collect()
    }

    /// Like [`ClusterKindJudge::groups`] restricted to `side`.
    fn groups_for(
        &self,
        members: &[usize],
        side: crate::buckets::GroupSide,
    ) -> Vec<(Vec<usize>, ClusterKind)> {
        self.groups(members)
            .into_iter()
            .filter(|(_, kind)| side.matches(*kind))
            .collect()
    }

    /// Parallel fold for large clusters outside outer sharding.
    ///
    /// # Errors
    ///
    /// Returns an error if the worker pool fails to initialise or a worker panics.
    fn groups_parallel(
        &self,
        members: &[usize],
    ) -> Result<Vec<(Vec<usize>, ClusterKind)>, crate::CoreError> {
        Ok(self.groups(members))
    }

    /// Like [`ClusterKindJudge::groups_parallel`] restricted to `side`.
    ///
    /// # Errors
    ///
    /// Returns an error if the worker pool fails to initialise or a worker panics.
    fn groups_parallel_for(
        &self,
        members: &[usize],
        side: crate::buckets::GroupSide,
    ) -> Result<Vec<(Vec<usize>, ClusterKind)>, crate::CoreError> {
        Ok(self
            .groups_parallel(members)?
            .into_iter()
            .filter(|(_, kind)| side.matches(*kind))
            .collect())
    }

    /// [PIPELINE-CLUSTER-SUBSUME-STRADDLE] The kind of a view the corpus
    /// never fingerprinted — two spans resolved against the trees —
    /// admitted as discovery would admit a window at that span, the
    /// interior-window content scope included, and classified as a
    /// member pair is, so a joined copied run is admitted by nothing
    /// weaker than every other view.
    fn span_kind(&self, left: &Fingerprint, right: &Fingerprint) -> Option<ClusterKind>;
}

impl std::fmt::Debug for dyn ClusterKindJudge + '_ {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ClusterKindJudge")
    }
}

/// Minimum number of logical locations required for a reportable
/// duplicate cluster after same-file overlap collapse.
const MIN_REPORTABLE_MEMBERS: usize = 2;

/// Fewest fused clusters per worker worth sharding the fold for: below
/// it the thread spawn and a worker's cold memo set cost more than the
/// clusters it would fold ([`crate::shard::worker_count`]).
const FOLD_SHARD_MIN_CLUSTERS: NonZeroUsize = match NonZeroUsize::new(256) {
    Some(floor) => floor,
    None => NonZeroUsize::MIN,
};

/// Fused clusters per claimed chunk: small enough that one family of
/// hundreds of members cannot hold the stage open on one worker, large
/// enough that a worker's memos stay warm across neighbouring clusters.
const FOLD_CHUNK_CLUSTERS: usize = 16;

/// Inputs to [`build_ranked_fused_clusters`]; stable ids come from [`identity`].
#[derive(Debug)]
pub struct ClusterBuildInputs<'a, L: BuildHasher> {
    /// Every live fingerprint, flat, in corpus order.
    pub fingerprints: &'a [Fingerprint],
    /// Transitive-closure components to rehydrate.
    pub fused_clusters: &'a [FusedCluster],
    /// Normalised trees the fingerprints walk.
    pub trees: &'a dyn crate::ast::TreeSource,
    /// Source bytes the straddle rule reads when two views' complete
    /// union is copied byte for byte but no sibling run joined them
    /// ([PIPELINE-CLUSTER-SUBSUME-STRADDLE]).
    pub sources: &'a HashMap<FileId, Vec<u8>>,
    /// `FileId → language_id` for declaration-scope matching.
    pub file_languages: &'a HashMap<FileId, &'static str, L>,
    /// `FileId → workspace-relative path` — the second input of the
    /// cluster id digest ([PIPELINE-DETERMINISM]).
    pub file_paths: &'a HashMap<FileId, PathBuf>,
    /// Names each reportable cluster's clone kind ([CLONE-KIND-FOLD]).
    pub kinds: &'a dyn ClusterKindJudge,
}

/// Builds ranked clusters from a fused-cluster list produced by
/// [`crate::pair::cluster_by_transitive_closure`]. Each `FusedCluster`
/// references fingerprint indices; this materialises the full [`Cluster`]
/// so ranking and rendering need not know how the cluster was discovered.
///
/// # Errors
///
/// Returns [`crate::CoreError::WorkerPool`] if the persistent worker pool
/// cannot be created.
pub fn build_ranked_fused_clusters<L: BuildHasher + Sync>(
    inputs: &ClusterBuildInputs<'_, L>,
) -> Result<Vec<Cluster>, crate::CoreError> {
    Ok(build_ranked_fused_clusters_reusing(inputs, &|_| None)?.clusters)
}

/// [PIPELINE-INCREMENTAL-ANALYSIS-CLUSTERS] One fused cluster's fold:
/// its reportable groups, as member indices with their kind.
pub(crate) type Folded = Vec<(Vec<usize>, ClusterKind)>;

/// A fold an earlier render made of the same fused cluster, when it
/// still holds.
pub(crate) type FoldReuse<'a> = &'a (dyn Fn(&FusedCluster) -> Option<Folded> + Sync);

/// The ranked clusters, every fused cluster's fold in input order, and
/// how many fused clusters were folded rather than reused.
pub(crate) struct RankedBuild {
    /// The ranked clusters.
    pub(crate) clusters: Vec<Cluster>,
    /// Each fused cluster's fold, positionally 1:1 with the input.
    pub(crate) folds: Vec<Folded>,
    /// Fused clusters folded in this build.
    pub(crate) folded: usize,
}

/// [`build_ranked_fused_clusters`] taking each fused cluster's fold from
/// `reuse` when it has one. Naming, coalescing and cross-cluster
/// subsumption still run over the whole set.
pub(crate) fn build_ranked_fused_clusters_reusing<L: BuildHasher + Sync>(
    inputs: &ClusterBuildInputs<'_, L>,
    reuse: FoldReuse<'_>,
) -> Result<RankedBuild, crate::CoreError> {
    let scopes = DeclarationScopes::new(inputs.trees, inputs.file_languages);
    let (folds, folded) = folds_of(inputs, &scopes, reuse)?;
    let drafts = inputs
        .fused_clusters
        .iter()
        .zip(&folds)
        .flat_map(|(fused, groups)| drafts_of(inputs.fingerprints, fused, groups))
        .collect();
    let mut clusters = name_clusters(
        coalesce_copied_runs(drafts, inputs.trees, inputs.kinds),
        inputs.file_paths,
    );
    let dropped_below_min_members = inputs.fused_clusters.len().saturating_sub(clusters.len());
    clusters.sort_by(|left, right| {
        right
            .mass
            .cmp(&left.mass)
            .then_with(|| left.id.cmp(&right.id))
    });
    let collapsed = collapse_cross_cluster_overlap(clusters, inputs.sources);
    log_ranked_cluster_distribution(
        &collapsed,
        inputs.fused_clusters.len(),
        dropped_below_min_members,
    );
    Ok(RankedBuild {
        clusters: collapsed,
        folds,
        folded,
    })
}

/// Minimum cluster members at which outer cluster sharding defers to
/// row-parallel measurement inside [`ClusterKindJudge::groups_parallel`].
const LARGE_FOLD_MEMBERS: usize = 128;

/// One fused cluster paired with its original input index.
type IndexedCluster<'a> = (usize, &'a FusedCluster);

/// Every fused cluster's fold, reused where `reuse` has one, and how many
/// were folded.
///
/// Small clusters shard across workers in chunks; large clusters (`> LARGE_FOLD_MEMBERS`)
/// run outside outer cluster sharding so their triangular pair matrices shard
/// across all Step 1 pool workers without nested dispatch ([PIPELINE-DETERMINISM]).
fn folds_of<L: BuildHasher + Sync>(
    inputs: &ClusterBuildInputs<'_, L>,
    scopes: &DeclarationScopes<'_, impl BuildHasher + Sync>,
    reuse: FoldReuse<'_>,
) -> Result<(Vec<Folded>, usize), crate::CoreError> {
    let (large, small): (Vec<IndexedCluster<'_>>, Vec<IndexedCluster<'_>>) = inputs
        .fused_clusters
        .iter()
        .enumerate()
        .partition(|(_, fused)| fused.members.len() > LARGE_FOLD_MEMBERS);
    let mut slots: Vec<Option<(Folded, bool)>> = vec![None; inputs.fused_clusters.len()];
    fold_small_clusters(&small, inputs, scopes, reuse, &mut slots)?;
    for (idx, fused) in large {
        let entry = match reuse(fused) {
            Some(folded) => (folded, false),
            None => (fold_parallel(inputs, fused, scopes)?, true),
        };
        if let Some(slot) = slots.get_mut(idx) {
            *slot = Some(entry);
        }
    }
    let rows: Vec<(Folded, bool)> = slots.into_iter().flatten().collect();
    let folded = rows.iter().filter(|(_, fresh)| *fresh).count();
    Ok((rows.into_iter().map(|(groups, _)| groups).collect(), folded))
}

/// Shards small clusters across Step 1 pool workers and stores them at original indices.
fn fold_small_clusters<L: BuildHasher + Sync>(
    small: &[(usize, &FusedCluster)],
    inputs: &ClusterBuildInputs<'_, L>,
    scopes: &DeclarationScopes<'_, impl BuildHasher + Sync>,
    reuse: FoldReuse<'_>,
    slots: &mut [Option<(Folded, bool)>],
) -> Result<(), crate::CoreError> {
    let workers = crate::shard::worker_count(small.len(), FOLD_SHARD_MIN_CLUSTERS);
    let (chunks, _states) = crate::shard::map_chunks(
        small.chunks(FOLD_CHUNK_CLUSTERS),
        workers,
        || (),
        |(), chunk: &[(usize, &FusedCluster)]| {
            chunk
                .iter()
                .map(|&(idx, fused)| {
                    let entry = reuse(fused).map_or_else(
                        || (fold(inputs, fused, scopes), true),
                        |folded| (folded, false),
                    );
                    (idx, entry)
                })
                .collect::<Vec<(usize, (Folded, bool))>>()
        },
    )?;
    for (idx, entry) in chunks.into_iter().flatten() {
        if let Some(slot) = slots.get_mut(idx) {
            *slot = Some(entry);
        }
    }
    Ok(())
}

/// Folds one large `FusedCluster` using row-parallel pair measurement on the pool.
fn fold_parallel<L: BuildHasher + Sync>(
    inputs: &ClusterBuildInputs<'_, L>,
    fused: &FusedCluster,
    scopes: &DeclarationScopes<'_, impl BuildHasher>,
) -> Result<Folded, crate::CoreError> {
    let occurrence_indices = collapse_overlapping_per_file(fused, inputs.fingerprints, scopes);
    if occurrence_indices.len() < MIN_REPORTABLE_MEMBERS {
        return Ok(Vec::new());
    }
    inputs.kinds.groups_parallel(&occurrence_indices)
}

/// Emits the structured GH#45 ranked-cluster distribution summary.
fn log_ranked_cluster_distribution(clusters: &[Cluster], input_total: usize, dropped: usize) {
    let largest_mass = clusters.first().map_or(0, |cluster| cluster.mass);
    tracing::info!(
        total = clusters.len(),
        input_total,
        dropped_below_min_members = dropped,
        largest_mass,
        "ranked clusters built",
    );
}

/// Folds one `FusedCluster` into its reportable groups. Same-file overlap
/// collapse can reduce a fused group to one logical location; those
/// groups are artifacts, not duplicates, and fold to nothing.
fn fold<L: BuildHasher + Sync>(
    inputs: &ClusterBuildInputs<'_, L>,
    fused: &FusedCluster,
    scopes: &DeclarationScopes<'_, impl BuildHasher>,
) -> Folded {
    let occurrence_indices = collapse_overlapping_per_file(fused, inputs.fingerprints, scopes);
    if occurrence_indices.len() < MIN_REPORTABLE_MEMBERS {
        return Vec::new();
    }
    inputs.kinds.groups(&occurrence_indices)
}

/// Rehydrates one fused cluster's folded groups into unnamed clusters.
fn drafts_of(fingerprints: &[Fingerprint], fused: &FusedCluster, groups: &Folded) -> Vec<Unnamed> {
    let rehydrate = |indices: &[usize]| -> Vec<Fingerprint> {
        indices
            .iter()
            .filter_map(|index| fingerprints.get(*index).cloned())
            .collect()
    };
    // Every group outlives this fold. Key by its slice address so siblings share
    // one immutable family without hashing or copying its fingerprints again.
    let mut families = HashMap::new();
    groups
        .iter()
        .map(|(indices, kind)| {
            let mut draft = materialize_cluster(rehydrate(indices), *kind, fused.shape_family);
            draft.fold_families = clone_supersets(indices, groups)
                .into_iter()
                .map(|family| {
                    Arc::clone(
                        families
                            .entry(family.as_ptr())
                            .or_insert_with(|| rehydrate(family).into()),
                    )
                })
                .collect();
            draft
        })
        .collect()
}

/// [CLONE-KIND-FOLD] Every clone group of one fold strictly containing
/// `indices`, in fold order: the families a stronger subset was cut from.
fn clone_supersets<'fold>(indices: &[usize], groups: &'fold Folded) -> Vec<&'fold [usize]> {
    let subset: BTreeSet<usize> = indices.iter().copied().collect();
    groups
        .iter()
        .filter(|(members, kind)| {
            kind.is_clone()
                && members.len() > subset.len()
                && subset.iter().all(|index| members.contains(index))
        })
        .map(|(members, _)| members.as_slice())
        .collect()
}

/// Builds the reportable cluster from already-filtered members, still
/// unnamed: its id waits on the whole set
/// ([`build_ranked_fused_clusters_reusing`]).
fn materialize_cluster(
    members: Vec<Fingerprint>,
    kind: ClusterKind,
    shape_family: Option<usize>,
) -> Unnamed {
    let size = members.len();
    let smallest_nodes = smallest_node_count(&members);
    let mass = duplicate_mass(kind, smallest_nodes, size);
    Unnamed {
        members,
        kind,
        mass,
        shape_family,
        fold_families: Vec::new(),
    }
}

/// Returns the smallest node count inside a reportable cluster.
fn smallest_node_count(members: &[Fingerprint]) -> usize {
    members
        .iter()
        .map(|member| member.node_count)
        .min()
        .unwrap_or(0)
}

/// Implements the [RANK-MASS-SUM] formula: duplicated mass only.
///
/// `mass = canonical_node_count × max(visible_occurrences − 1, 0)`
#[must_use]
pub(crate) fn duplicate_mass(
    kind: ClusterKind,
    canonical_node_count: usize,
    visible_occurrences: usize,
) -> u64 {
    if !kind.is_clone() {
        return 0;
    }
    let nodes = u64::try_from(canonical_node_count).unwrap_or(u64::MAX);
    let copies = u64::try_from(visible_occurrences.saturating_sub(1)).unwrap_or(u64::MAX);
    nodes.saturating_mul(copies)
}

/// Node floor at which an enclosed family has the standing of copied
/// blocks rather than idiom lines, so a concatenation of it is elected
/// out of the component in favour of the family itself
/// ([PIPELINE-CLUSTER-ELECT-CONTAINER]).
pub(crate) const VERBATIM_OVERTURN_MIN_NODES: usize = 16;

#[cfg(test)]
mod tests {
    use super::*;

    /// [CLONE-KIND-FOLD] A stronger subset is a piece of every clone group
    /// of its fold that contains it, not only the widest: a noise verdict
    /// on the middle family must still reach the subset.
    #[test]
    fn a_fold_subset_names_every_clone_family_it_was_cut_from() {
        let groups: Folded = vec![
            (vec![1, 2], ClusterKind::Identical),
            (vec![0, 1, 2], ClusterKind::NearlyIdentical),
            (vec![3, 0, 1, 2], ClusterKind::LooselySimilar),
            (vec![4, 1, 2], ClusterKind::StructuralOnly),
        ];
        let file_id = crate::state::FileRegistry::new().register(PathBuf::from("fold.rs"));
        let fingerprints: Vec<_> = (0..5)
            .map(|start| Fingerprint {
                hash: [0; 32],
                file_id,
                byte_range: crate::ast::ByteRange {
                    start,
                    end: start + 1,
                },
                node_count: 1,
            })
            .collect();
        let fused = FusedCluster {
            members: (0..5).collect(),
            edges: vec![],
            shape_family: None,
        };
        let drafts = drafts_of(&fingerprints, &fused, &groups);
        let pair_family = drafts.first().and_then(|draft| draft.fold_families.last());
        let triple_family = drafts.get(1).and_then(|draft| draft.fold_families.first());
        assert!(
            pair_family
                .zip(triple_family)
                .is_some_and(|(left, right)| Arc::ptr_eq(left, right)),
            "the same four-member family must occupy one allocation for both subsets"
        );
        assert_eq!(
            clone_supersets(&[1, 2], &groups),
            vec![[0, 1, 2].as_slice(), [3, 0, 1, 2].as_slice()],
            "both clone families hold the identical pair; the shape-only group is no family"
        );
        assert_eq!(
            clone_supersets(&[0, 1, 2], &groups),
            vec![[3, 0, 1, 2].as_slice()]
        );
        assert_eq!(
            clone_supersets(&[3, 0, 1, 2], &groups),
            Vec::<&[usize]>::new(),
            "the widest family is cut from nothing"
        );
    }
}

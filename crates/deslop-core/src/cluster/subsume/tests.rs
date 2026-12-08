//! Work-counter and differential parity tests for cross-cluster subsumption
//! ([PIPELINE-CLUSTER-SUBSUME], #700/#616).

use std::collections::HashMap;

use super::{
    collapse_cross_cluster_overlap,
    kernel::{resolve, Region},
    survivor::same_region_survivor,
    tally::SubsumeTally,
};
use crate::{
    ast::ByteRange,
    buckets::ClusterKind,
    cluster::Cluster,
    fingerprint::Fingerprint,
    state::{FileId, FileRegistry},
};

/// Disjoint clusters over the same two-file set (19,900 naive quadratic pairs).
const DISJOINT_CLUSTERS: usize = 200;
/// Span width for each disjoint cluster member.
const SPAN_WIDTH: usize = 40;
/// Gap between adjacent disjoint clusters in each file.
const SPAN_STRIDE: usize = 100;
/// Upper bound on evaluated pairs for 200 disjoint clusters + 4 nested pairs.
const MAX_SWEEP_EVALUATIONS: u64 = 128;

fn make_fp(file_id: FileId, start: usize, end: usize) -> Fingerprint {
    Fingerprint {
        hash: [1_u8; 32],
        file_id,
        byte_range: ByteRange { start, end },
        node_count: 20,
    }
}

fn make_cluster(id: &str, members: Vec<Fingerprint>, mass: u64, kind: ClusterKind) -> Cluster {
    Cluster {
        id: id.to_owned(),
        members,
        mass,
        kind,
        shape_family: None,
        fold_families: Vec::new(),
    }
}

/// Brute-force reference verifying `Region` builds the exact same directed edges
/// as checking every unordered pair `(first, second)` with `same_region_survivor`.
fn brute_force_survivors(clusters: &[Cluster], sources: &HashMap<FileId, Vec<u8>>) -> Vec<String> {
    let mut by_file_set: std::collections::BTreeMap<Vec<FileId>, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (idx, cluster) in clusters.iter().enumerate() {
        by_file_set
            .entry(super::file_set(&cluster.members))
            .or_default()
            .push(idx);
    }
    let mut published = vec![false; clusters.len()];
    for group in by_file_set.values() {
        let views: Vec<&Cluster> = group.iter().filter_map(|&idx| clusters.get(idx)).collect();
        let mut tally = SubsumeTally::new(views.len(), 1);
        let region = Region::new_brute_force_for_test(views, &mut tally, sources);
        for local in resolve(&region, &mut tally) {
            if let Some(slot) = group.get(local).and_then(|&idx| published.get_mut(idx)) {
                *slot = true;
            }
        }
    }
    clusters
        .iter()
        .zip(published)
        .filter(|&(_, keep)| keep)
        .map(|(cluster, _)| cluster.id.clone())
        .collect()
}

#[test]
fn subsume_sweep_line_skips_disjoint_views_in_same_file_set() {
    let mut registry = FileRegistry::new();
    let f1 = registry.register("a.rs".into());
    let f2 = registry.register("b.rs".into());
    let mut clusters = Vec::with_capacity(DISJOINT_CLUSTERS + 4);
    for idx in 0..DISJOINT_CLUSTERS {
        let start = idx * SPAN_STRIDE;
        let end = start + SPAN_WIDTH;
        clusters.push(make_cluster(
            &format!("d{idx}"),
            vec![make_fp(f1, start, end), make_fp(f2, start, end)],
            40,
            ClusterKind::Identical,
        ));
    }
    for idx in 0..4 {
        let start = idx * SPAN_STRIDE + 5;
        let end = start + 20;
        clusters.push(make_cluster(
            &format!("n{idx}"),
            vec![make_fp(f1, start, end), make_fp(f2, start, end)],
            20,
            ClusterKind::Identical,
        ));
    }
    let views: Vec<&Cluster> = clusters.iter().collect();
    let sources = HashMap::new();
    let mut tally = SubsumeTally::new(views.len(), 1);
    let region = Region::new(views, &mut tally, &sources);
    let survivors = resolve(&region, &mut tally);
    assert_eq!(survivors.len(), DISJOINT_CLUSTERS);
    assert!(
        tally.evaluated_count() <= MAX_SWEEP_EVALUATIONS,
        "sweep-line must prune disjoint views in a shared file set (evaluated={}, cap={MAX_SWEEP_EVALUATIONS})",
        tally.evaluated_count()
    );
}

type Span = (FileId, usize, usize);

fn pair_cluster(id: &str, left: Span, right: Span, mass: u64, kind: ClusterKind) -> Cluster {
    make_cluster(
        id,
        vec![
            make_fp(left.0, left.1, left.2),
            make_fp(right.0, right.1, right.2),
        ],
        mass,
        kind,
    )
}

fn two_member_clusters(f1: FileId, f2: FileId, f3: FileId) -> Vec<Cluster> {
    let specs: [(&str, Span, Span, u64, ClusterKind); 10] = [
        (
            "outer",
            (f1, 10, 100),
            (f2, 10, 100),
            90,
            ClusterKind::Identical,
        ),
        (
            "inner",
            (f1, 20, 80),
            (f2, 20, 80),
            60,
            ClusterKind::Identical,
        ),
        (
            "cross_a",
            (f1, 200, 320),
            (f2, 210, 300),
            80,
            ClusterKind::NearlyIdentical,
        ),
        (
            "cross_b",
            (f1, 210, 300),
            (f2, 200, 320),
            80,
            ClusterKind::NearlyIdentical,
        ),
        (
            "coarse",
            (f1, 400, 600),
            (f2, 400, 600),
            200,
            ClusterKind::Identical,
        ),
        (
            "gap_mid",
            (f1, 800, 850),
            (f2, 800, 850),
            50,
            ClusterKind::Identical,
        ),
        (
            "shape_outer",
            (f1, 1100, 1300),
            (f2, 1100, 1300),
            150,
            ClusterKind::Identical,
        ),
        (
            "touch_left",
            (f1, 1400, 1450),
            (f2, 1400, 1450),
            50,
            ClusterKind::Identical,
        ),
        (
            "touch_right",
            (f1, 1450, 1500),
            (f2, 1450, 1500),
            50,
            ClusterKind::Identical,
        ),
        (
            "other_fs",
            (f1, 10, 100),
            (f3, 10, 100),
            90,
            ClusterKind::Identical,
        ),
    ];
    specs
        .into_iter()
        .map(|(id, left, right, mass, kind)| pair_cluster(id, left, right, mass, kind))
        .collect()
}

fn multi_member_clusters(f1: FileId, f2: FileId, f3: FileId) -> Vec<Cluster> {
    let build = |id: &str, spans: &[Span], mass: u64, kind: ClusterKind| {
        let members = spans.iter().map(|&(f, s, e)| make_fp(f, s, e)).collect();
        make_cluster(id, members, mass, kind)
    };
    vec![
        build(
            "fine",
            &[
                (f1, 410, 450),
                (f1, 500, 540),
                (f2, 410, 450),
                (f2, 500, 540),
            ],
            120,
            ClusterKind::Identical,
        ),
        build(
            "multi_wide",
            &[
                (f1, 700, 760),
                (f1, 900, 960),
                (f2, 700, 760),
                (f2, 900, 960),
            ],
            110,
            ClusterKind::SameBehavior,
        ),
        build(
            "multi_inner",
            &[
                (f1, 710, 750),
                (f1, 910, 950),
                (f2, 710, 750),
                (f2, 910, 950),
            ],
            80,
            ClusterKind::SameBehavior,
        ),
        build(
            "shape_inner",
            &[(f1, 1110, 1150), (f1, 1200, 1240), (f2, 1110, 1150)],
            40,
            ClusterKind::StructuralOnly,
        ),
        // 3-file views with nested, multi-occurrence, and straddling cases.
        build(
            "tri_outer",
            &[(f1, 100, 300), (f2, 100, 300), (f3, 100, 300)],
            210,
            ClusterKind::Identical,
        ),
        build(
            "tri_inner",
            &[(f1, 120, 220), (f2, 120, 220), (f3, 120, 220)],
            120,
            ClusterKind::Identical,
        ),
        build(
            "tri_straddle_a",
            &[(f1, 500, 620), (f2, 500, 620), (f3, 500, 620)],
            100,
            ClusterKind::NearlyIdentical,
        ),
        build(
            "tri_straddle_b",
            &[(f1, 560, 680), (f2, 560, 680), (f3, 560, 680)],
            100,
            ClusterKind::NearlyIdentical,
        ),
        build(
            "tri_straddle_core",
            &[(f1, 570, 610), (f2, 570, 610), (f3, 570, 610)],
            50,
            ClusterKind::Identical,
        ),
        build(
            "tri_multi_outer",
            &[
                (f1, 800, 860),
                (f1, 900, 960),
                (f2, 800, 860),
                (f3, 800, 860),
            ],
            150,
            ClusterKind::SameBehavior,
        ),
        build(
            "tri_multi_inner",
            &[
                (f1, 810, 850),
                (f1, 910, 950),
                (f2, 810, 850),
                (f3, 810, 850),
            ],
            90,
            ClusterKind::SameBehavior,
        ),
    ]
}

fn mixed_region_clusters(f1: FileId, f2: FileId, f3: FileId) -> Vec<Cluster> {
    let mut clusters = two_member_clusters(f1, f2, f3);
    clusters.extend(multi_member_clusters(f1, f2, f3));
    clusters
}

#[test]
fn sweep_line_subsumption_matches_brute_force_on_mixed_regions() {
    let mut registry = FileRegistry::new();
    let f1 = registry.register("a.rs".into());
    let f2 = registry.register("b.rs".into());
    let f3 = registry.register("c.rs".into());
    let sources: HashMap<FileId, Vec<u8>> = [
        (f1, vec![b'a'; 2000]),
        (f2, vec![b'a'; 2000]),
        (f3, vec![b'b'; 2000]),
    ]
    .into_iter()
    .collect();
    let clusters = mixed_region_clusters(f1, f2, f3);
    let expected = brute_force_survivors(&clusters, &sources);
    let actual: Vec<String> = collapse_cross_cluster_overlap(clusters, &sources)
        .into_iter()
        .map(|cluster| cluster.id)
        .collect();
    assert_eq!(actual, expected);
    let _ = same_region_survivor;
}

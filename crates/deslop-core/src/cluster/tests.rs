//! Unit tests for cluster fold-family provenance ([CLONE-KIND-FOLD]).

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

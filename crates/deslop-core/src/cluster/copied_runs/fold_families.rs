//! [CLONE-KIND-FOLD] A joined run is a piece of a fold family only while
//! that family still holds it: the union a join adds may reach past the
//! family the seed window was cut from, and must not inherit its noise
//! verdict there.

use std::sync::Arc;

use super::{
    coalesced_renamed, files, member_ranges, renamed_drafts, test_member, COMPLETE, COPIES, FIRST,
    MAXIMAL, MISSING_RUN, WINDOW_HASH, WINDOW_NODES,
};
use crate::{buckets::ClusterKind, fingerprint::Fingerprint, state::FileId};

/// A family whose every member spans `range` in its own file.
fn family(files: [FileId; COPIES], range: crate::ast::ByteRange) -> Arc<[Fingerprint]> {
    files
        .map(|file| test_member(file, range, WINDOW_NODES, WINDOW_HASH))
        .into()
}

#[test]
fn a_joined_run_keeps_only_the_fold_families_that_still_hold_it() -> Result<(), &'static str> {
    let files = files();
    let narrow = family(files, FIRST);
    let wide = family(files, MAXIMAL);
    let drafts = renamed_drafts(files)
        .into_iter()
        .map(|mut draft| {
            draft.fold_families = vec![Arc::clone(&narrow), Arc::clone(&wide)];
            draft
        })
        .collect();
    let result = coalesced_renamed(drafts, files, Some(ClusterKind::NearlyIdentical));
    let run = result.last().ok_or(MISSING_RUN)?;
    assert_eq!(
        member_ranges(run),
        vec![COMPLETE; COPIES],
        "the joined run is added"
    );
    assert_eq!(
        run.fold_families,
        vec![wide],
        "the family ending inside the run no longer holds it; the enclosing family does"
    );
    let windows: Vec<usize> = result
        .iter()
        .take(COPIES)
        .map(|window| window.fold_families.len())
        .collect();
    assert_eq!(
        windows,
        vec![2; COPIES],
        "the seed windows keep both families"
    );
    Ok(())
}

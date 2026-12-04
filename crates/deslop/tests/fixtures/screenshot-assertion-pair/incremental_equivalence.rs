//! [CLONE-KIND-TESTING] The screenshot pair: two incremental-equivalence
//! tests, frozen as they stood when the screenshot was taken. Their
//! assertion sequences differ only in arguments and messages.

fn editing_one_file_matches_the_cold_report_of_the_post_edit_tree() -> Result<()> {
    let (_guard, root, cold, _warm) = seeded_warm_root()?;
    fs::write(root.join("dup_c.rs"), REPLACEMENT_FN)?;
    let incremental = run(&root, true)?;
    assert_cache_stats(&incremental, 4, 1, "post-edit incremental");
    assert_ne!(
        without_cache_stats(&incremental),
        without_cache_stats(&cold),
        "rewriting dup_c.rs must change the report — otherwise this scenario compares nothing"
    );
    let truth = cold_truth(&corpus_with_dup_c("dup_c.rs", REPLACEMENT_FN))?;
    assert_report_shape(&incremental, 5, &DUPLICATE_PAIR, "post-edit incremental")?;
    assert_report_shape(&truth, 5, &DUPLICATE_PAIR, "post-edit ground truth")?;
    assert_reports_equal(&incremental, &truth, "one-file edit");
    Ok(())
}

fn adding_a_duplicate_file_matches_the_cold_report_of_the_grown_tree() -> Result<()> {
    let (_guard, root, _cold, _warm) = seeded_warm_root()?;
    fs::write(root.join("dup_d.rs"), dup_source(DELTA_BANNER))?;
    let incremental = run(&root, true)?;
    assert_cache_stats(&incremental, 5, 1, "post-add incremental");
    let truth = cold_truth(&corpus_with_dup_d())?;
    assert_report_shape(&incremental, 6, &DUPLICATE_QUAD, "post-add incremental")?;
    assert_report_shape(&truth, 6, &DUPLICATE_QUAD, "post-add ground truth")?;
    assert_reports_equal(&incremental, &truth, "file add");
    Ok(())
}

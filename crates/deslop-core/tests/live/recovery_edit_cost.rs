//! [PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY] Editing one file inside a large
//! shape family (`>= 256` same-hash members) reuses settled copy-recovery edges
//! and probes only the changed endpoints instead of re-walking and re-parsing
//! every untouched member (#713).

#![cfg(feature = "live")]

use std::{fmt::Write as _, fs, path::Path};

use anyhow::{Context, Result};
use deslop_core::live::AnalysisSession;

use crate::common::{
    live_edits::{comparable, observed_with, parse_u64_field, save_edit, touches_every_file},
    live_session, CapturedEvents,
};

/// Unrelated star centre sorting first so its bucket star never welds the
/// copies behind it and copy recovery must walk the whole same-hash group.
const STAR_FILE: &str = "A00_StarCenter.cs";
/// Three files holding an identical copy inside the large shape family,
/// sorting after the filler files so deleting the first copy removes a
/// copy-recovery spanning-tree bridge without shifting filler LSH band centres.
const COPY_FILES: [&str; 3] = ["D01_CopyA.cs", "D02_CopyB.cs", "D03_CopyC.cs"];
/// Two files holding a renamed near-copy inside the large shape family.
const RENAMED_FILES: [&str; 2] = ["B04_RenameA.cs", "B05_RenameB.cs"];
/// Edited file sorting last that also holds a member of the large shape family.
const EDITED_FILE: &str = "Z99_Edited.cs";
/// Untouched filler files carrying distinct same-shape methods so the hash
/// group exceeds `PARALLEL_GROUP_MEMBERS` (256).
const FILLER_FILES: usize = 26;
/// Distinct same-shape methods per filler file (`26 * 10 = 260` filler members).
const FILLER_METHODS_PER_FILE: usize = 10;
/// Tracing message emitted once per pass by copy recovery with `probed`.
const RECOVERY_LOG: &str = "copy edges recovered";
/// Tracing message emitted right after copy recovery with its `trees_parsed` delta.
const RECOVERY_TREES_LOG: &str = "copy recovery trees parsed";
/// Maximum files copy recovery may parse on a single-file edit when 26 filler
/// files sit untouched in the same 266-member hash group.
const MAX_EDIT_TREES_PARSED: u64 = 18;
/// Minimum probe-count reduction factor on a single-file edit versus the cold
/// pass (`probed * MIN_PROBE_REDUCTION <= cold_probed`, i.e. >= 50x fewer).
const MIN_PROBE_REDUCTION: u64 = 50;

/// One C# method matching the shared shape hash with caller-chosen identifiers
/// and literals so distinct pairs fail the content gate while copies weld.
fn shaped_method(name: &str, tag: &str, scale: u32, offset: u32) -> String {
    format!(
        "        public int {name}(int input, int limit)\n\
         \x20       {{\n\
         \x20           var total = input * {scale} + {offset};\n\
         \x20           var label = \"{tag}\";\n\
         \x20           if (total > limit) {{ total = total - label.Length; }}\n\
         \x20           else {{ total = total + label.Length; }}\n\
         \x20           return total;\n\
         \x20       }}\n"
    )
}

/// Wraps `methods` in a C# class in its own namespace.
fn csharp_file(ns: &str, cls: &str, methods: &str) -> String {
    format!("namespace {ns}\n{{\n    public class {cls}\n    {{\n{methods}    }}\n}}\n")
}

/// The shared identical copy method placed in `COPY_FILES`.
fn copy_method() -> String {
    shaped_method("ComputeInvoice", "invoice-settled-payload", 17, 43)
}

/// A renamed near-copy method for `RENAMED_FILES`.
fn renamed_method(var_name: &str, limit_name: &str, extra_tag: &str) -> String {
    format!(
        "        public int ComputePayroll(int {var_name}, int {limit_name})\n\
         \x20       {{\n\
         \x20           var subtotal = {var_name} * 29 + 71;\n\
         \x20           var banner = \"payroll-{extra_tag}-payload\";\n\
         \x20           if (subtotal > {limit_name}) {{ subtotal = subtotal - banner.Length; }}\n\
         \x20           else {{ subtotal = subtotal + banner.Length; }}\n\
         \x20           return subtotal;\n\
         \x20       }}\n"
    )
}

/// Writes the 260+ member large same-hash workspace under `root`.
fn seed_large_family(root: &Path) -> Result<()> {
    fs::write(
        root.join(STAR_FILE),
        csharp_file(
            "StarNs",
            "StarCenter",
            &shaped_method("UnrelatedStar", "star-center-unique-alpha", 997, 881),
        ),
    )?;
    for (idx, file) in COPY_FILES.iter().enumerate() {
        fs::write(
            root.join(file),
            csharp_file(
                &format!("CopyNs{idx}"),
                &format!("CopyCls{idx}"),
                &copy_method(),
            ),
        )?;
    }
    fs::write(
        root.join(RENAMED_FILES[0]),
        csharp_file("RenNs0", "RenCls0", &renamed_method("gross", "cap", "core")),
    )?;
    fs::write(
        root.join(RENAMED_FILES[1]),
        csharp_file(
            "RenNs1",
            "RenCls1",
            &renamed_method("salary", "ceil", "core"),
        ),
    )?;
    for file_idx in 0..FILLER_FILES {
        let mut methods = String::new();
        for method_idx in 0..FILLER_METHODS_PER_FILE {
            let ordinal = file_idx
                .saturating_mul(FILLER_METHODS_PER_FILE)
                .saturating_add(method_idx);
            let method = shaped_method(
                &format!("FillerOp{ordinal}"),
                &format!("filler-unique-tag-{ordinal:04}-payload"),
                u32::try_from(ordinal.saturating_mul(3).saturating_add(101)).unwrap_or(101),
                u32::try_from(ordinal.saturating_mul(5).saturating_add(211)).unwrap_or(211),
            );
            let _written = write!(methods, "{method}");
        }
        let name = format!("C{file_idx:02}_Filler.cs");
        fs::write(
            root.join(name),
            csharp_file(
                &format!("FillNs{file_idx}"),
                &format!("FillCls{file_idx}"),
                &methods,
            ),
        )?;
    }
    fs::write(
        root.join(EDITED_FILE),
        csharp_file(
            "EditedNs",
            "EditedCls",
            &shaped_method("EditedDistinct", "edited-unique-zeta-0", 613, 733),
        ),
    )?;
    Ok(())
}

/// Reads `(probed, recovery_trees_parsed)` from the captured tracing events.
fn recovery_metrics(captured: &CapturedEvents) -> Result<(u64, u64)> {
    let probed = captured
        .events(RECOVERY_LOG)?
        .last()
        .map(|ev| parse_u64_field(&ev.values, "probed"))
        .transpose()?
        .unwrap_or(0);
    let trees = captured
        .events(RECOVERY_TREES_LOG)?
        .last()
        .map(|ev| parse_u64_field(&ev.values, "trees_parsed"))
        .transpose()?
        .unwrap_or(0);
    Ok((probed, trees))
}

/// Asserts `live`'s report matches a fresh cold scan of `root` bit-for-bit.
fn assert_matches_cold(live: &AnalysisSession, root: &Path, step: &str) -> Result<()> {
    let cold = live_session(root)?;
    assert_eq!(
        comparable(&live.report())?,
        comparable(&cold.report())?,
        "{step}: incremental report drifted from cold scan"
    );
    Ok(())
}

/// Asserts that `files` all appear together in at least one reported cluster.
fn assert_grouped(live: &AnalysisSession, files: &[&str], step: &str) {
    let found = live
        .report()
        .clusters
        .iter()
        .any(|cluster| touches_every_file(cluster, files));
    assert!(found, "{step}: expected cluster covering {files:?}");
}

#[test]
fn editing_one_file_in_large_shape_family_reuses_settled_recovery_work() -> Result<()> {
    let workspace = tempfile::tempdir().context("tempdir")?;
    let root = workspace.path();
    seed_large_family(root)?;

    // Cold pass: walks the 266-member indexed hash group and parses filler files.
    let (mut session, (cold_probed, cold_trees)) =
        observed_with(|| live_session(root), recovery_metrics)?;
    assert!(
        cold_trees >= u64::try_from(FILLER_FILES).unwrap_or(0),
        "cold pass must parse the filler files ({cold_trees}), or the test is blind"
    );
    assert_grouped(&session, &COPY_FILES, "cold identical copies");
    assert_grouped(&session, &RENAMED_FILES, "cold renamed copies");

    // 1. Append an unrelated function to Z99_Edited.cs: Z99's existing member
    //    is re-indexed, but the 260+ settled members must NOT be re-parsed or re-walked.
    let with_extra = csharp_file(
        "EditedNs",
        "EditedCls",
        &format!(
            "{}        public int ProbeExtra() => 42;\n",
            shaped_method("EditedDistinct", "edited-unique-zeta-0", 613, 733)
        ),
    );
    let ((), (edit1_probed, edit1_trees)) = observed_with(
        || save_edit(&mut session, root, EDITED_FILE, &with_extra, 1),
        recovery_metrics,
    )?;
    assert_matches_cold(&session, root, "append unrelated function")?;
    assert!(
        edit1_probed.saturating_mul(MIN_PROBE_REDUCTION) <= cold_probed,
        "edit 1 probed {edit1_probed} pairs (cold={cold_probed}, need >={MIN_PROBE_REDUCTION}x reduction)"
    );
    assert!(
        edit1_trees <= MAX_EDIT_TREES_PARSED,
        "edit 1 recovery parsed {edit1_trees} trees (cold={cold_trees}, cap={MAX_EDIT_TREES_PARSED}, edit1_probed={edit1_probed}, cold_probed={cold_probed}); untouched filler files were re-parsed"
    );

    // 2. Edit Z99_Edited.cs so its shaped method becomes a copy of COPY_FILES.
    let joined_copy = csharp_file("EditedNs", "EditedCls", &copy_method());
    let ((), (edit2_probed, edit2_trees)) = observed_with(
        || save_edit(&mut session, root, EDITED_FILE, &joined_copy, 2),
        recovery_metrics,
    )?;
    assert_matches_cold(&session, root, "join identical copy cluster")?;
    assert_grouped(
        &session,
        &[COPY_FILES[0], COPY_FILES[1], COPY_FILES[2], EDITED_FILE],
        "Z99 joins copy cluster",
    );
    assert!(
        edit2_trees <= MAX_EDIT_TREES_PARSED,
        "edit 2 recovery parsed {edit2_trees} trees (cap={MAX_EDIT_TREES_PARSED})"
    );
    assert!(
        edit2_probed.saturating_mul(MIN_PROBE_REDUCTION) <= cold_probed,
        "edit 2 probed {edit2_probed} pairs (cold={cold_probed}, need >={MIN_PROBE_REDUCTION}x reduction)"
    );

    // 3. Edit Z99_Edited.cs to leave COPY_FILES and become distinct again.
    let left_copy = csharp_file(
        "EditedNs",
        "EditedCls",
        &shaped_method("EditedDistinctAgain", "edited-unique-zeta-3", 619, 739),
    );
    let ((), (edit3_probed, edit3_trees)) = observed_with(
        || save_edit(&mut session, root, EDITED_FILE, &left_copy, 3),
        recovery_metrics,
    )?;
    assert_matches_cold(&session, root, "leave identical copy cluster")?;
    assert!(
        edit3_trees <= MAX_EDIT_TREES_PARSED,
        "edit 3 recovery parsed {edit3_trees} trees (cap={MAX_EDIT_TREES_PARSED})"
    );
    assert!(
        edit3_probed.saturating_mul(MIN_PROBE_REDUCTION) <= cold_probed,
        "edit 3 probed {edit3_probed} pairs (cold={cold_probed}, need >={MIN_PROBE_REDUCTION}x reduction)"
    );

    // 4. Delete B01_CopyA.cs — the first member (spanning-tree bridge!) of COPY_FILES.
    //    B02 and B03 MUST reconnect and stay clustered, without re-walking all 260 fillers!
    let b01_path = root.join(COPY_FILES[0]);
    let b01_saved = fs::read_to_string(&b01_path)?;
    fs::remove_file(&b01_path)?;
    let ((), (del_probed, del_trees)) = observed_with(
        || {
            session
                .apply_changes(std::slice::from_ref(&b01_path))
                .map(drop)
                .map_err(Into::into)
        },
        recovery_metrics,
    )?;
    assert_matches_cold(&session, root, "delete spanning-tree bridge B01")?;
    assert_grouped(
        &session,
        &[COPY_FILES[1], COPY_FILES[2]],
        "B02+B03 reconnected",
    );
    assert!(
        del_trees <= MAX_EDIT_TREES_PARSED,
        "bridge deletion recovery parsed {del_trees} trees (cap={MAX_EDIT_TREES_PARSED})"
    );
    assert!(
        del_probed.saturating_mul(MIN_PROBE_REDUCTION) <= cold_probed,
        "bridge deletion probed {del_probed} pairs (cold={cold_probed}, need >={MIN_PROBE_REDUCTION}x reduction)"
    );

    // 5. Restore B01_CopyA.cs and verify full 3-file cluster returns identically.
    save_edit(&mut session, root, COPY_FILES[0], &b01_saved, 5)?;
    assert_matches_cold(&session, root, "restore B01")?;
    assert_grouped(&session, &COPY_FILES, "restored 3-file copy cluster");
    Ok(())
}

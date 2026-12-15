//! [LANG-CAND-OSPREY] A discipline line (`theorem …`) reaches Deslop as one
//! opaque run of text, so that text is the only thing telling theorems apart.

use super::*;

const MIN_NODES: &str = "10";
const ACCESS_FILE: &str = "access.ospml";
const LEDGER_FILE: &str = "ledger.ospml";
const COPY_FILE: &str = "mirror.ospml";
const STRUCTURAL_ONLY_KIND: &str = "structural_only";
const IDENTICAL_KIND: &str = "identical";
const EXPECTED_LANGUAGE: &str = "osprey-ml";
const EXPECTED_RANK: u64 = 1;
const ACCESS: &str = "// osprey: types=dependent

module Access
    theorem editorReads (Editor Reader : Prop) (read : Editor → Reader) (e : Editor) : Reader := read e
    theorem adminReads (Admin Editor Reader : Prop) (promote : Admin → Editor) (read : Editor → Reader) : Admin → Reader := fun (a : Admin) => read (promote a)
    theorem ownerWrites (Owner Writer : Prop) (write : Owner → Writer) (o : Owner) : Writer := write o
    theorem guestLeaves (Guest : Prop) (g : Guest) : Guest := g
";
const LEDGER: &str = "// osprey: types=dependent

module Ledger
    theorem debitSettles (Debit Settled : Prop) (post : Debit → Settled) : Debit → Settled := post
    theorem openingHolds (Balance Open : Prop) (b : Balance) (carry : Balance → Open) : Open := carry b
    theorem creditIsIdentity (Credit : Prop) : Credit → Credit := fun (c : Credit) => c
    theorem feeFollows (Fee Debit Total : Prop) (f : Fee) (sum : Fee → Debit → Total) (d : Debit) : Total := sum f d
";

/// Two modules of unrelated theorems share only their count. Before their
/// text was read, the modules reported as Nearly identical from end to end.
#[test]
fn different_theorems_are_not_copies() -> Result<()> {
    let clones = clones_among(&[(ACCESS_FILE, ACCESS), (LEDGER_FILE, LEDGER)])?;
    assert!(clones.is_empty(), "unrelated theorems: {clones:#?}");
    Ok(())
}

/// The control: the same theorems twice are a copy, and the unrelated module
/// beside them joins nothing.
#[test]
fn copied_theorems_are_reported_without_their_unrelated_neighbour() -> Result<()> {
    let clones = clones_among(&[
        (ACCESS_FILE, ACCESS),
        (LEDGER_FILE, LEDGER),
        (COPY_FILE, ACCESS),
    ])?;
    assert_eq!(clones.len(), 1, "one copied module: {clones:#?}");
    let cluster = require_cluster_spanning(&clones, ACCESS_FILE, COPY_FILE)?;
    assert_rank_and_kind(cluster, EXPECTED_RANK, IDENTICAL_KIND);
    assert!(!cluster_file_basenames(cluster).contains(LEDGER_FILE));
    let occurrences = require_array(cluster, "/occurrences", "copied theorems")?;
    assert_eq!(occurrences.len(), 2);
    for occurrence in occurrences {
        assert_eq!(
            field(occurrence, "language").as_str(),
            Some(EXPECTED_LANGUAGE)
        );
    }
    Ok(())
}

/// Scans `files` and returns every reported clone, requiring each file analysed.
fn clones_among(files: &[(&str, &str)]) -> Result<Vec<Value>> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("modules");
    fs::create_dir_all(&root)?;
    for (name, source) in files {
        fs::write(root.join(name), source)?;
    }
    let prefix = tmp.path().join(REPORT_OUTPUT_STEM);
    run_scan(&root, &prefix, &[MIN_NODES_FLAG, MIN_NODES])?;
    let json = fs::read_to_string(with_ext(&prefix, "json"))?;
    assert_eq!(files_analysed(&json)?, u64::try_from(files.len())?);
    let clusters = report_clusters(&json)?.into_iter();
    Ok(clusters
        .filter(|cluster| field(cluster, "kind").as_str() != Some(STRUCTURAL_ONLY_KIND))
        .collect())
}

//! [CORPUS-RECALL] Contract over the corpus manifests themselves.
//!
//! The curated Type-2 recall gate reads `must_find_type2` out of
//! `corpus/*.json`. Every one of those lists was empty at one point, so the
//! gate iterated nothing, reported no failure, and read as green — a check
//! that asserts nothing is indistinguishable from a check that passes. These
//! tests make that state fail loudly instead.
//!
//! [TEST-SELECTION-SKIP] They read JSON only, so unlike the `corpus_repos`
//! gate they need no clone on disk and carry no `#[ignore]` — they run in
//! `make test`. A contract that only ran in `make test-corpus` would have been
//! absent from exactly the pipeline that let the lists go empty, and a name
//! filter would have taken them anyway: `--skip corpus_` matched this file's
//! whole target by its name alone (gh #412).

use std::{collections::BTreeSet, fs};

use anyhow::{Context, Result};
use deslop_test_support::{
    corpus::{describes_a_repository, file_stem, prose_field, repo_root, KNOWN_FAILURES_PATH},
    corpus_judge::{DETERMINISM_CHECKS, GATE_CHECKS, SCAN_CHECKS},
    read_json,
};
use serde_json::Value;

/// The corpus manifests, each with its file stem. The files that describe no
/// single repository — the check registry, the score-gate thresholds, and the
/// judging queue — are not manifests and are excluded.
fn manifests() -> Result<Vec<(String, Value)>> {
    let directory = repo_root().join("corpus");
    let mut found = Vec::new();
    for entry in fs::read_dir(&directory).context("corpus/ must be readable")? {
        let path = entry?.path();
        if describes_a_repository(&path)? {
            let manifest: Value = read_json(&path)?;
            found.push((file_stem(&path), manifest));
        }
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    assert!(
        found.len() >= 9,
        "the corpus lost manifests: only {:?} remain",
        found.iter().map(|(name, _)| name).collect::<Vec<_>>()
    );
    Ok(found)
}

/// The curated entries of one manifest, empty when the key is absent.
fn curated(manifest: &Value) -> &[Value] {
    manifest
        .get("must_find_type2")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

#[test]
fn curated_type2_ground_truth_exists_and_is_not_confined_to_one_language() -> Result<()> {
    let manifests = manifests()?;
    let languages: Vec<&str> = manifests
        .iter()
        .filter(|(_, manifest)| !curated(manifest).is_empty())
        .filter_map(|(_, manifest)| manifest.get("language").and_then(Value::as_str))
        .collect();

    assert!(
        !languages.is_empty(),
        "no manifest curates `must_find_type2`, so the curated Type-2 recall gate iterates \
         nothing and passes while asserting nothing. Hand-verify a rename pair and list it."
    );
    assert!(
        languages.contains(&"rust"),
        "curated Type-2 ground truth covers {languages:?} but not rust; a Rust-only recall \
         regression would pass this gate"
    );
    assert!(
        languages.contains(&"typescript"),
        "curated Type-2 ground truth covers {languages:?} but not typescript; a \
         TypeScript-only recall regression would pass this gate"
    );
    Ok(())
}

#[test]
fn every_curated_type2_entry_names_a_verifiable_cross_file_pair() -> Result<()> {
    for (name, manifest) in manifests()? {
        for entry in curated(&manifest) {
            let files: Vec<&str> = entry
                .get("files")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert_ground_truth_pair(&name, &files, entry);
            assert_curated_extent(&name, &files, entry);
        }
    }
    Ok(())
}

/// Every curated entry must pin its extent. `min_nodes` is the floor
/// [CORPUS-RECALL] compares against the reported `canonical_node_count`;
/// without it, any cluster touching both curated paths satisfies the recall
/// check, however small — the vacuous green gh #439 documents. The judge
/// fails an uncurated entry at gate time; this refuses the manifest before
/// any scan is paid for.
fn assert_curated_extent(name: &str, files: &[&str], entry: &Value) {
    let min_nodes = entry.get("min_nodes").and_then(Value::as_u64);
    assert!(
        min_nodes.is_some_and(|nodes| nodes > 0),
        "{name}: curated entry for {files:?} must curate a positive `min_nodes` extent \
         floor, measured against the pinned clone and set below build-to-build drift \
         (gh #439)"
    );
}

/// One curated entry must name at least two distinct files and carry the
/// human evidence. An entry naming no files satisfies the span predicate
/// vacuously, and one with no `verified` note cannot be re-checked by the
/// next person, so both are silent holes rather than ground truth.
fn assert_ground_truth_pair(name: &str, files: &[&str], entry: &Value) {
    assert!(
        files.len() >= 2,
        "{name}: a curated Type-2 entry names {files:?} — a rename pair spans two files"
    );
    let mut distinct = files.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        files.len(),
        "{name}: a curated Type-2 entry repeats a file in {files:?}, so a single occurrence \
         could satisfy it"
    );
    assert!(
        prose_field(entry, "why").len() > 40,
        "{name}: curated entry for {files:?} must say what the duplicated code is"
    );
    assert!(
        prose_field(entry, "verified").len() > 40,
        "{name}: curated entry for {files:?} must record how a human verified the rename, so \
         the claim can be re-checked rather than trusted"
    );
}

#[test]
fn a_manifest_status_never_contradicts_its_curated_list() -> Result<()> {
    for (name, manifest) in manifests()? {
        let status = prose_field(&manifest, "must_find_type2_status");
        let uncurated = status.contains("NOT YET CURATED");
        if curated(&manifest).is_empty() {
            assert!(
                status.is_empty() || uncurated,
                "{name}: curates no Type-2 pair but its status claims otherwise: {status}"
            );
        } else {
            assert!(
                !status.is_empty() && !uncurated,
                "{name}: curates Type-2 pairs but its status is missing or still says the \
                 repository is uncurated: {status}"
            );
        }
    }
    Ok(())
}

#[test]
fn every_manifest_curates_a_non_vacuous_scan_scope() -> Result<()> {
    for (name, manifest) in manifests()? {
        assert_positive_file_floor(&name, &manifest);
        assert_valid_cluster_band(&name, &manifest);
    }
    Ok(())
}

/// Requires a positive lower bound for the number of files reached by a scan.
fn assert_positive_file_floor(name: &str, manifest: &Value) {
    let minimum = manifest.get("expect_files_min").and_then(Value::as_u64);
    assert!(
        minimum.is_some_and(|value| value > 0),
        "{name}: `expect_files_min` must be a positive curated floor; without it, a scan that \
         analysed zero files can pass every cluster assertion"
    );
}

/// Requires a positive, ordered inclusive band for the report's cluster count.
fn assert_valid_cluster_band(name: &str, manifest: &Value) {
    let band = manifest.get("expect_clusters");
    let minimum = band
        .and_then(|value| value.get("min"))
        .and_then(Value::as_u64);
    let maximum = band
        .and_then(|value| value.get("max"))
        .and_then(Value::as_u64);
    assert!(
        matches!((minimum, maximum), (Some(min), Some(max)) if min > 0 && min <= max),
        "{name}: `expect_clusters` must have a positive `min` no greater than `max`; without \
         a curated band, a repository-wide detection collapse or explosion passes silently"
    );
}

/// One keyed section of the known-failures baseline.
fn baseline_section(name: &str) -> Result<serde_json::Map<String, Value>> {
    let baseline: Value = read_json(&repo_root().join(KNOWN_FAILURES_PATH))?;
    baseline
        .get(name)
        .and_then(Value::as_object)
        .cloned()
        .with_context(|| format!("the baseline carries {name}"))
}

/// Every check some corpus gate evaluates.
fn evaluated_checks() -> BTreeSet<&'static str> {
    [GATE_CHECKS, DETERMINISM_CHECKS, SCAN_CHECKS]
        .concat()
        .into_iter()
        .collect()
}

/// [CORPUS-BASELINE] A description nothing evaluates promises accuracy cover
/// that does not exist, and a check nobody describes cannot be read.
#[test]
fn the_baseline_describes_exactly_the_checks_the_gates_evaluate() -> Result<()> {
    let described = baseline_section("_checks")?;
    let named: BTreeSet<&str> = described.keys().map(String::as_str).collect();
    assert_eq!(named, evaluated_checks(), "described against evaluated");
    for (check, description) in &described {
        let prose = description.as_str().unwrap_or_default().trim();
        assert!(!prose.is_empty(), "{check} needs a description");
    }
    Ok(())
}

/// [CORPUS-BASELINE] A tracked failure names a check that runs and its issue.
#[test]
fn every_tracked_failure_names_a_real_check_and_its_issue() -> Result<()> {
    let evaluated = evaluated_checks();
    let issues = baseline_section("_issues")?;
    for (repository, checks) in baseline_section("known_failures")? {
        for check in checks.as_array().context("a list of check ids")? {
            let id = check.as_str().context("a check id")?;
            assert!(evaluated.contains(id), "{repository} tracks unknown {id}");
            let issue = issues.get(&format!("{repository}/{id}"));
            assert!(
                issue.is_some_and(Value::is_u64),
                "{repository}/{id} has no issue"
            );
        }
    }
    Ok(())
}

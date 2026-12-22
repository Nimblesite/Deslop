//! Informational eligibility when shape equality hides different authored spans.

use std::collections::HashMap;

use super::*;
use crate::{
    ast::{ByteRange, NormalizedNode},
    buckets::CONTENT_SUPPORT_FLOOR,
    cluster_fixtures,
    config::RoutingTuning,
    content::{ContentMeasurer, PairScope},
    fingerprint::Fingerprint,
    lang::shared::IDENTIFIER_KIND,
    registry_fixtures::rust_pair_ids,
    state::FileId,
};

const SOURCE: &[u8] = b"abcd";
const CHANGED_SOURCE: &[u8] = b"wxyz";
const LANGUAGE: &str = "rust";
const OTHER_LANGUAGE: &str = "typescript";
const ROOT_KIND: &str = "block";
const START: usize = 0;
const LEFT_DIVIDE: usize = 2;
const SHIFTED_DIVIDE: usize = 1;
const FAMILY_MEMBERS: &[usize] = &[0, 1];
const NO_INFORMATION: usize = 0;
const ONE_INFORMATION: usize = 1;

struct TextFixture {
    fingerprints: [Fingerprint; 2],
    trees: [NormalizedNode; 2],
    sources: HashMap<FileId, Vec<u8>>,
    languages: HashMap<FileId, &'static str>,
}

fn tree(file_id: FileId, divide: usize) -> NormalizedNode {
    let range = ByteRange {
        start: START,
        end: SOURCE.len(),
    };
    let leaf = |start, end| {
        NormalizedNode::new(
            IDENTIFIER_KIND,
            Vec::new(),
            ByteRange { start, end },
            file_id,
        )
    };
    NormalizedNode::new(
        ROOT_KIND,
        vec![leaf(START, divide), leaf(divide, SOURCE.len())],
        range,
        file_id,
    )
}

fn fixture(right_source: &[u8], right_language: &'static str, divide: usize) -> TextFixture {
    let (left_id, right_id) = rust_pair_ids();
    let trees = [tree(left_id, LEFT_DIVIDE), tree(right_id, divide)];
    let fingerprints = trees.each_ref().map(cluster_fixtures::fingerprint_of);
    TextFixture {
        fingerprints,
        trees,
        sources: HashMap::from([
            (left_id, SOURCE.to_vec()),
            (right_id, right_source.to_vec()),
        ]),
        languages: HashMap::from([(left_id, LANGUAGE), (right_id, right_language)]),
    }
}

fn family() -> FusedCluster {
    cluster_fixtures::family(FAMILY_MEMBERS, &[])
}

fn eligible(text: &TextFixture) -> Vec<FusedCluster> {
    eligible_information(
        &[family()],
        &text.fingerprints,
        &text.trees,
        &text.sources,
        &text.languages,
        RoutingTuning::default(),
        &|_| None,
    )
}

/// Requires `text` to retain exactly one informational relation, over the
/// whole family.
fn assert_one_information(text: &TextFixture) {
    let retained = eligible(text);
    assert_eq!(retained.len(), ONE_INFORMATION);
    assert_eq!(
        retained.first().map(|found| found.members.as_slice()),
        Some(FAMILY_MEMBERS)
    );
}

/// [CLONE-BUCKETS-STRUCTURAL-ONLY-COUNT-BOUND] Proven identical
/// authored frontiers have no informational relation to publish.
#[test]
fn informational_eligibility_skips_exact_text_with_equal_shape() {
    let text = fixture(SOURCE, LANGUAGE, LEFT_DIVIDE);
    assert_eq!(eligible(&text).len(), NO_INFORMATION);
}

/// [CLONE-BUCKETS-STRUCTURAL-ONLY-COUNT-BOUND] Changed authored text
/// can still produce a Type-III informational relation.
#[test]
fn informational_eligibility_retains_changed_text_with_equal_shape() {
    assert_one_information(&fixture(CHANGED_SOURCE, LANGUAGE, LEFT_DIVIDE));
}

#[test]
fn informational_eligibility_retains_cross_language_text() {
    assert_one_information(&fixture(SOURCE, OTHER_LANGUAGE, LEFT_DIVIDE));
}

/// [CLONE-BUCKETS-STRUCTURAL-ONLY-COUNT-BOUND] Equal whole text cannot
/// erase a possible Type-III pair when its authored leaves disagree.
#[test]
fn equal_hash_and_text_with_shifted_leaves_remains_informational() {
    let text = fixture(SOURCE, LANGUAGE, SHIFTED_DIVIDE);
    let [left, right] = &text.fingerprints;
    assert_eq!(left.hash, right.hash);
    let trees: HashMap<_, _> = text.trees.iter().map(|tree| (tree.file_id, tree)).collect();
    let mut measurer = ContentMeasurer::default();
    let pair = measurer.pair((left, right), &trees, &text.sources, &text.languages);
    let scope = PairScope {
        same_file: false,
        interior: false,
        core: false,
    };
    assert!(pair.resolved());
    assert!(pair.whole(&text.sources, scope).support() < CONTENT_SUPPORT_FLOOR);
    assert_eq!(eligible(&text).len(), ONE_INFORMATION);
}

/// [CLONE-BUCKETS-STRUCTURAL-ONLY-COUNT-BOUND] (#566) A same-hash family whose
/// constant authored positions force every pair's agreement above
/// `shape_only_max_content` can never yield `StructuralOnly` and must be
/// skipped before pairwise grouping, while a family with zero shared authored
/// positions stays eligible.
#[test]
fn informational_eligibility_skips_constant_authored_agreement_above_ceiling() {
    let shared_prefix = fixture(b"abxy", LANGUAGE, LEFT_DIVIDE);
    assert_eq!(
        eligible(&shared_prefix).len(),
        NO_INFORMATION,
        "1 constant authored leaf out of 2 forces agreement >= 0.50 > 0.05"
    );
    let fully_distinct = fixture(CHANGED_SOURCE, LANGUAGE, LEFT_DIVIDE);
    assert_one_information(&fully_distinct);
}

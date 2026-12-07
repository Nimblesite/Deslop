//! Role-mismatch unit tests for [`super::apply_pair_content_gate`].

use std::collections::HashMap;

use super::apply_pair_content_gate;
use crate::{
    ast::ByteRange,
    cluster_filters::ParseCache,
    fingerprint::Fingerprint,
    pair::{CandidatePair, PairScore},
    state::{FileId, FileRegistry},
};

const PYTHON: &str = "python";
const RUST: &str = "rust";
const TYPE_SOURCE: &str = "struct RequestEnvelope { id: u64 }\n";
const FUNCTION_SOURCE: &str = "fn build_request(id: u64) -> u64 { id }\n";
const EMBEDDING_MEGA_TYPE_SOURCE: &str = "class TestSandboxEmbodiedLiveEditHttp:\n    async def test_api_file_patch_is_observable_in_next_chat_turn(self, client):\n        assert client\n";
const EMBEDDING_MEGA_FUNCTION_SOURCE: &str = "async def test_workspace_status(client, workspace):\n    response = await client.get('/status')\n    assert response.status_code == 200\n";
const EMBEDDING_EVIDENCE: f64 = 0.90;
const NODE_COUNT: usize = 40;

#[test]
fn embedding_role_mismatch_is_rejected_before_closure() -> Result<(), crate::CoreError> {
    let survivors = surviving_role_pairs(RUST, TYPE_SOURCE, FUNCTION_SOURCE)?;
    assert_eq!(
        survivors, 0,
        "a type/function pair carried only by embedding evidence must not reach closure"
    );
    Ok(())
}

#[test]
fn embedding_same_role_pair_reaches_closure() -> Result<(), crate::CoreError> {
    let survivors = surviving_role_pairs(RUST, FUNCTION_SOURCE, FUNCTION_SOURCE)?;
    assert_eq!(
        survivors, 1,
        "the role guard must not reject two function endpoints"
    );
    Ok(())
}

/// [CLONE-NOISE-EMBEDDING-ROLE-MISMATCH] A topic-similar class/function
/// edge may not weld an unrelated embedding-discovered component.
#[test]
fn embedding_mega_class_function_edge_is_rejected_before_closure() -> Result<(), crate::CoreError> {
    let survivors = surviving_role_pairs(
        PYTHON,
        EMBEDDING_MEGA_TYPE_SOURCE,
        EMBEDDING_MEGA_FUNCTION_SOURCE,
    )?;
    assert_eq!(
        survivors, 0,
        "a class/function edge must be rejected before it can form an embedding component"
    );
    Ok(())
}

fn surviving_role_pairs(
    language: &'static str,
    left: &str,
    right: &str,
) -> Result<usize, crate::CoreError> {
    let (fingerprints, sources, languages) = role_fixture(language, left, right);
    let mut pairs = vec![embedding_pair()];
    assert_eq!(
        pairs.len(),
        1,
        "the fixture must begin with one candidate edge"
    );
    apply_pair_content_gate(
        &mut pairs,
        &fingerprints,
        &[],
        &sources,
        &languages,
        &ParseCache::new(),
        &|_| None,
    )?;
    Ok(pairs.len())
}

/// Fixture corpus for the role-gate unit test: fingerprints, sources and languages.
type RoleCorpus = (
    Vec<Fingerprint>,
    HashMap<FileId, Vec<u8>>,
    HashMap<FileId, &'static str>,
);

fn role_fixture(language: &'static str, left_source: &str, right_source: &str) -> RoleCorpus {
    let mut registry = FileRegistry::new();
    let left = registry.register("left.rs".into());
    let right = registry.register("right.rs".into());
    let fingerprints = vec![
        fingerprint(left, left_source.len()),
        fingerprint(right, right_source.len()),
    ];
    let sources = HashMap::from([
        (left, left_source.as_bytes().to_vec()),
        (right, right_source.as_bytes().to_vec()),
    ]);
    let languages = HashMap::from([(left, language), (right, language)]);
    (fingerprints, sources, languages)
}

fn fingerprint(file_id: FileId, end: usize) -> Fingerprint {
    Fingerprint {
        hash: [u8::try_from(end).unwrap_or(u8::MAX); 32],
        file_id,
        byte_range: ByteRange { start: 0, end },
        node_count: NODE_COUNT,
    }
}

fn embedding_pair() -> CandidatePair {
    CandidatePair {
        left: 0,
        right: 1,
        endpoint_node_counts: (NODE_COUNT, NODE_COUNT),
        lsh_only_node_floor: NODE_COUNT,
        lsh_only_min_jaccard: 0.0,
        fused_min_score: 0.85,
        shared_subtree_overlap: 0.0,
        verified_async_core: false,
        score: PairScore {
            structural: 0.0,
            token_jaccard: 0.0,
            embedding_cos: EMBEDDING_EVIDENCE,
        },
    }
}

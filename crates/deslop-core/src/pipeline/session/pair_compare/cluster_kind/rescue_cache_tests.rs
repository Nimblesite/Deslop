//! [FUSED-SHARED-SUBTREE-MEMO] A rank fold reuses fully measured rescue overlap.

use std::fs;

use tempfile::TempDir;

use super::ClusterKindMeasurer;
use crate::{
    ast::{ByteRange, NormalizedNode},
    embedding::EmbeddingMode,
    fingerprint::Fingerprint,
    lang::{python, LanguageParser},
    overlap::OverlapMeasurer,
    pair::{CandidatePair, PairScore, FUSED_THRESHOLD, SHARED_SUBTREE_MIN_OVERLAP},
    pipeline::{EmbeddingSettings, PipelineSession},
    state::FileId,
};

const MIN_NODES: u32 = 1;
const LEFT_NAME: &str = "ledger.py";
const RIGHT_NAME: &str = "book.py";
const LEFT_SOURCE: &str = "def settle(item):\n    value = item.base\n    value = value + item.tax\n    value = value + item.fee\n    value = value - item.credit\n    value = value + item.postage\n    item.record(value)\n    return value\n";
const RIGHT_SOURCE: &str = "def settle(item):\n    value = item.base\n    value = value + item.tax\n    value = value + item.fee\n    value = value + item.postage\n    item.record(value)\n    return value\n";
const NO_ALIGNMENTS: u64 = 0;
const ONE_HIT: u64 = 1;
const ONE_ALIGNMENT: u64 = 1;
const NO_HITS: u64 = 0;
const MEMBERS_IN_FOLD: u64 = 3;
const NO_SIGNAL: f64 = 0.0;
const BELOW_FLOOR: f64 = 0.5;
const NO_INDEX: usize = 0;
const NO_NODES: usize = 0;
const BASE_PAIR: CandidatePair = CandidatePair {
    left: NO_INDEX,
    right: NO_INDEX,
    endpoint_node_counts: (NO_NODES, NO_NODES),
    lsh_only_node_floor: NO_NODES,
    lsh_only_min_jaccard: FUSED_THRESHOLD,
    fused_min_score: FUSED_THRESHOLD,
    shared_subtree_overlap: NO_SIGNAL,
    verified_async_core: false,
    score: PairScore {
        structural: NO_SIGNAL,
        token_jaccard: NO_SIGNAL,
        embedding_cos: NO_SIGNAL,
    },
};

fn workspace() -> Result<TempDir, String> {
    let temp = TempDir::new().map_err(|error| error.to_string())?;
    fs::write(temp.path().join(LEFT_NAME), LEFT_SOURCE).map_err(|error| error.to_string())?;
    fs::write(temp.path().join(RIGHT_NAME), RIGHT_SOURCE).map_err(|error| error.to_string())?;
    Ok(temp)
}

fn embeddings_off() -> EmbeddingSettings<'static> {
    EmbeddingSettings {
        mode: EmbeddingMode::Off,
        provider: None,
        batch_yield: None,
        progress: None,
    }
}

fn endpoint(session: &PipelineSession, file_id: FileId) -> Result<usize, String> {
    session
        .store
        .fingerprints()
        .iter()
        .enumerate()
        .filter(|(_, fingerprint)| fingerprint.file_id == file_id)
        .max_by_key(|(_, fingerprint)| fingerprint.node_count)
        .map(|(index, _)| index)
        .ok_or_else(|| "a fingerprint for each source file".to_owned())
}

fn parsed_trees(
    session: &PipelineSession,
    files: &[FileId],
) -> Result<Vec<NormalizedNode>, String> {
    files
        .iter()
        .map(|file_id| {
            let source = session
                .sources
                .get(file_id)
                .ok_or("held fixture source missing")?;
            python::PARSER
                .parse_and_normalize(source, *file_id)
                .map_err(|error| error.to_string())
        })
        .collect()
}

fn candidate_pair(
    indices: [usize; 2],
    fingerprints: &[Fingerprint],
    score: f64,
) -> Result<CandidatePair, String> {
    let [left_index, right_index] = indices;
    let (left, right) = indexed_endpoints(fingerprints, indices)?;
    let smaller = left.node_count.min(right.node_count);
    Ok(CandidatePair {
        left: left_index,
        right: right_index,
        endpoint_node_counts: (smaller, left.node_count.max(right.node_count)),
        lsh_only_node_floor: smaller,
        shared_subtree_overlap: score,
        ..BASE_PAIR
    })
}

fn initialized_fixture() -> Result<(PipelineSession, Vec<FileId>), String> {
    let temp = workspace()?;
    let (session, _report) = PipelineSession::initialise(
        temp.path().to_path_buf(),
        MIN_NODES,
        false,
        None,
        embeddings_off(),
    )
    .map_err(|error| error.to_string())?;
    let mut files: Vec<_> = session.sources.keys().copied().collect();
    files.sort_unstable();
    Ok((session, files))
}

fn candidate_indices(session: &PipelineSession, files: &[FileId]) -> Result<[usize; 2], String> {
    let mut endpoints: Vec<_> = files
        .iter()
        .map(|file_id| endpoint(session, *file_id))
        .collect::<Result<_, _>>()?;
    endpoints.sort_unstable();
    endpoints
        .try_into()
        .map_err(|_| "two endpoint files required".to_owned())
}

fn measured_score(
    indices: [usize; 2],
    fingerprints: &[Fingerprint],
    trees: &dyn crate::ast::TreeSource,
) -> Result<f64, String> {
    let (left, right) = indexed_endpoints(fingerprints, indices)?;
    assert_ne!(left.hash, right.hash, "an insertion changes the tree hash");
    let exact = OverlapMeasurer::new(trees).rescue_overlap(left, right);
    assert!(
        exact >= SHARED_SUBTREE_MIN_OVERLAP,
        "rescue exact overlap: {exact}"
    );
    Ok(exact)
}

/// The ranked fixture with its pair's endpoints, as the session
/// fingerprints them.
struct Ranked {
    session: PipelineSession,
    trees: Vec<NormalizedNode>,
    pair: CandidatePair,
    exact: f64,
    endpoints: [Fingerprint; 2],
}

fn ranked_fixture() -> Result<Ranked, String> {
    let (session, files) = initialized_fixture()?;
    let trees = parsed_trees(&session, &files)?;
    let fingerprints = session.store.fingerprints();
    let indices = candidate_indices(&session, &files)?;
    let exact = measured_score(indices, fingerprints, &trees)?;
    let pair = candidate_pair(indices, fingerprints, exact)?;
    let (left, right) = pair_endpoints(fingerprints, &pair)?;
    let endpoints = [left.clone(), right.clone()];
    Ok(Ranked {
        session,
        trees,
        pair,
        exact,
        endpoints,
    })
}

fn pair_endpoints<'a>(
    fingerprints: &'a [Fingerprint],
    pair: &CandidatePair,
) -> Result<(&'a Fingerprint, &'a Fingerprint), String> {
    indexed_endpoints(fingerprints, [pair.left, pair.right])
}

fn indexed_endpoints(
    fingerprints: &[Fingerprint],
    indices: [usize; 2],
) -> Result<(&Fingerprint, &Fingerprint), String> {
    let [left_index, right_index] = indices;
    let left = fingerprints
        .get(left_index)
        .ok_or("left endpoint missing")?;
    let right = fingerprints
        .get(right_index)
        .ok_or("right endpoint missing")?;
    Ok((left, right))
}

/// The render's fold judge over `pairs`, with the rescue context the
/// render builds from the same pairs.
fn judge_over<'corpus>(
    session: &'corpus PipelineSession,
    trees: &'corpus dyn crate::ast::TreeSource,
    pairs: &[CandidatePair],
) -> ClusterKindMeasurer<'corpus> {
    let fingerprints = session.store.fingerprints();
    let rescue = crate::overlap::RescueContext::new(
        pairs,
        fingerprints,
        trees,
        &session.sources,
        &session.file_languages,
        usize::try_from(session.min_nodes).unwrap_or(usize::MAX),
    );
    ClusterKindMeasurer::new(session, fingerprints, trees, &[], pairs, rescue)
}

/// Measures the pair and pins its score bit for bit, with how many
/// alignments and exact memo hits answering it took.
fn assert_measured(
    overlap: &mut OverlapMeasurer<'_>,
    [left, right]: [&Fingerprint; 2],
    score: f64,
    (alignments, exact_hits): (u64, u64),
) {
    assert_eq!(overlap.overlap(left, right).to_bits(), score.to_bits());
    assert_eq!(overlap.stats().alignments, alignments);
    assert_eq!(overlap.stats().exact_hits, exact_hits);
}

/// Asks a fold judged over `pair` for the fixture's overlap and pins the
/// exact score with the alignments and memo hits it cost.
fn assert_ranked_overlap(ranked: &Ranked, pair: CandidatePair, cost: (u64, u64)) {
    let judge = judge_over(&ranked.session, &ranked.trees, &[pair]);
    let [left, right] = &ranked.endpoints;
    assert_measured(
        &mut judge.lease().overlap,
        [left, right],
        ranked.exact,
        cost,
    );
}

/// [FUSED-SHARED-SUBTREE-MEMO] Only exact rescue scores can become
/// ranked overlap cache hits; the rank pass must not repeat alignment, and a
/// rescue bound below its floor cannot answer ranking's exact overlap query.
#[test]
fn ranked_fold_reuses_exact_rescue_alignment_and_never_a_bound() -> Result<(), String> {
    let ranked = ranked_fixture()?;
    assert_ranked_overlap(&ranked, ranked.pair, (NO_ALIGNMENTS, ONE_HIT));
    let bound = CandidatePair {
        shared_subtree_overlap: BELOW_FLOOR,
        ..ranked.pair
    };
    assert_ranked_overlap(&ranked, bound, (ONE_ALIGNMENT, NO_HITS));
    Ok(())
}

/// [FUSED-SHARED-SUBTREE-MEMO] A cached score never hides an endpoint
/// whose byte range does not resolve to a normalised view.
#[test]
fn seeded_score_does_not_answer_unresolved_endpoint() -> Result<(), String> {
    let Ranked {
        session: _,
        trees,
        pair: _,
        exact,
        endpoints: [mut left, right],
    } = ranked_fixture()?;
    left.byte_range = ByteRange {
        start: usize::MAX,
        end: usize::MAX,
    };
    let mut overlap = OverlapMeasurer::new(&trees);
    overlap.remember_rescued_exact(&left, &right, exact);
    assert_measured(
        &mut overlap,
        [&left, &right],
        NO_SIGNAL,
        (NO_ALIGNMENTS, NO_HITS),
    );
    Ok(())
}

/// The pair's two endpoints plus the largest other fingerprint in the
/// left endpoint's file: a three-member fold with one interior partner.
fn fold_members(
    session: &PipelineSession,
    pair: &CandidatePair,
    left: &Fingerprint,
) -> Result<[usize; 3], String> {
    let interior = session
        .store
        .fingerprints()
        .iter()
        .enumerate()
        .filter(|(index, fingerprint)| *index != pair.left && fingerprint.file_id == left.file_id)
        .max_by_key(|(_, fingerprint)| fingerprint.node_count)
        .map(|(index, _)| index)
        .ok_or("a second fingerprint in the left file")?;
    Ok([pair.left, pair.right, interior])
}

/// The ranked fixture and the three-member fold over it.
fn ranked_fold() -> Result<(Ranked, [usize; 3]), String> {
    let ranked = ranked_fixture()?;
    let [left, _right] = &ranked.endpoints;
    let members = fold_members(&ranked.session, &ranked.pair, left)?;
    Ok((ranked, members))
}

/// [FUSED-SHARED-SUBTREE-MEMO] A fold reads each member's own facts once,
/// however many partners the member is measured against.
#[test]
fn a_fold_resolves_each_member_once() -> Result<(), String> {
    use crate::cluster::ClusterKindJudge;
    let (
        Ranked {
            session,
            trees,
            pair,
            ..
        },
        members,
    ) = ranked_fold()?;
    let judge = judge_over(&session, &trees, &[pair]);
    let groups = judge.groups(&members);
    let axes = judge.lease();
    assert!(!groups.is_empty(), "the two copies fold into a group");
    assert!(
        axes.overlap.stats().endpoint_facts <= MEMBERS_IN_FOLD,
        "facts resolved {} times for {MEMBERS_IN_FOLD} members",
        axes.overlap.stats().endpoint_facts
    );
    assert!(axes.overlap.stats().endpoint_facts >= ONE_HIT);
    Ok(())
}

/// Work-counter gate (#700): rescued exact alignments live in one shared
/// read-only map instead of being copied into every worker's bounded 16k memo,
/// so an early rescued pair is never evicted when the corpus holds >16k rescued
/// pairs.
#[test]
fn shared_rescued_map_retains_all_entries_past_worker_memo_cap() -> Result<(), String> {
    const OVERFLOW_RESCUED: usize = 16_500;
    let Ranked {
        session,
        trees,
        pair,
        exact,
        endpoints: [left, right],
    } = ranked_fixture()?;
    let mut fingerprints = session.store.fingerprints().to_vec();
    let base_idx = fingerprints.len();
    for idx in 0..=OVERFLOW_RESCUED {
        let mut hash = [0_u8; 32];
        let bytes = idx.to_le_bytes();
        if let Some(slot) = hash.get_mut(..bytes.len()) {
            slot.copy_from_slice(&bytes);
        }
        fingerprints.push(Fingerprint {
            hash,
            file_id: left.file_id,
            byte_range: left.byte_range,
            node_count: left.node_count,
        });
    }
    let mut pairs = Vec::with_capacity(OVERFLOW_RESCUED + 1);
    pairs.push(pair);
    for idx in 0..OVERFLOW_RESCUED {
        pairs.push(CandidatePair {
            left: base_idx + idx,
            right: base_idx + idx + 1,
            shared_subtree_overlap: SHARED_SUBTREE_MIN_OVERLAP,
            ..BASE_PAIR
        });
    }
    let rescue = crate::overlap::RescueContext::new(
        &pairs,
        &fingerprints,
        &trees,
        &session.sources,
        &session.file_languages,
        usize::try_from(session.min_nodes).unwrap_or(usize::MAX),
    );
    let judge = ClusterKindMeasurer::new(&session, &fingerprints, &trees, &[], &pairs, rescue);
    let mut axes = judge.lease();
    // The early rescued pair must survive >16k rescued pairs without re-aligning.
    assert_measured(
        &mut axes.overlap,
        [&left, &right],
        exact,
        (NO_ALIGNMENTS, ONE_HIT),
    );
    Ok(())
}

/// Parity gate ([FUSED-SHARED-SUBTREE-MEMO], #700): folding with the shared
/// rescued exact map produces the exact same groups and kinds as folding
/// without any seeded rescue scores (measuring alignments from scratch).
#[test]
fn fold_with_shared_exact_memo_matches_unseeded_fold() -> Result<(), String> {
    use crate::cluster::ClusterKindJudge;
    let (
        Ranked {
            session,
            trees,
            pair,
            ..
        },
        members,
    ) = ranked_fold()?;
    let seeded_judge = judge_over(&session, &trees, &[pair]);
    let mut unseeded_pair = pair;
    unseeded_pair.shared_subtree_overlap = NO_SIGNAL;
    let unseeded_judge = judge_over(&session, &trees, &[unseeded_pair]);
    assert_eq!(
        seeded_judge.groups(&members),
        unseeded_judge.groups(&members),
        "shared rescued exact memo must agree bit-for-bit with unseeded fold"
    );
    Ok(())
}

//! [FUSED-SHARED-SUBTREE-HARD-CONTENT] Hard whole-endpoint contradictions
//! are terminal even when an aligned core would otherwise look copied.

use std::collections::HashMap;

use super::{
    core_verdict,
    shard_equivalence_tests::{eligible_pair, parse, run_shard},
    RescueContext,
};
use crate::{
    content::{ContentContradiction, ContentMeasurer},
    overlap::{core::CoreVerdict, tally::RescueTally, OverlapMeasurer},
    registry_fixtures::rust_pair_ids,
    state::FileId,
};

const LEFT_SOURCE: &str = "fn compute(seed: i32) -> i32 { let mut total = seed; total = total + 1; total = total + 2; total = total + 3; total = total + 4; total = total + 5; total = total + 6; total = total + 7; total = total + 8; total }";
const OPERATOR_DRIFT_SOURCE: &str = "fn compute(seed: i32) -> i32 { let mut total = seed; total = total + 1; total = total + 2; total = total + 3; total = total - 4; total = total + 5; total = total + 6; total = total + 7; total = total + 8; total }";
const COPIED_EXTENSION_SOURCE: &str = "fn compute(seed: i32) -> i32 { let mut total = seed; total = total + 1; total = total + 2; total = total + 3; total = total + 4; total = total + 5; total = total + 6; total = total + 7; total = total + 8; total = total + 9; total }";
const SOFT_REFUSAL_SOURCE: &str = "fn collect(base: i32) -> i32 { let mut result = base; result = base + 11; result = result + 12; result = base + 13; result = result + 14; result = base + 15; result = result + 16; result = base + 17; result = result + 18; result = base + 19; result }";
const NO_ALIGNMENTS: u64 = 0;
const ONE_ALIGNMENT: u64 = 1;
const NO_RESCUES: u64 = 0;
const ONE_RESCUE: u64 = 1;
const ONE_SKIP: u64 = 1;
const ZERO_OVERLAP: f64 = 0.0;
const CORE_FLOOR: usize = 1;
const LEFT_INDEX: usize = 0;
const RIGHT_INDEX: usize = 1;

/// What measuring one fixture pair produced: the pair after rescue, the
/// rescue tallies, the measurer's work counts and the direct core verdict.
struct Measured {
    /// The candidate pair after the rescue pass.
    pair: crate::pair::CandidatePair,
    /// Rescue-pass counters.
    tally: RescueTally,
    /// Overlap measurer's work counts.
    stats: crate::overlap::MeasureStats,
    /// The canonical content judgement of the aligned core, measured directly.
    core: CoreVerdict,
}

fn measure_pair(right_source: &str) -> Result<Measured, String> {
    let (left_id, right_id) = rust_pair_ids();
    let left = parse(LEFT_SOURCE, left_id)?;
    let right = parse(right_source, right_id)?;
    let mut pair = eligible_pair(left.1.node_count);
    pair.endpoint_node_counts = (
        left.1.node_count.min(right.1.node_count),
        left.1.node_count.max(right.1.node_count),
    );
    let mut pairs = [pair];
    let fingerprints = [left.1, right.1];
    let trees = [left.0, right.0];
    let sources = HashMap::<FileId, Vec<u8>>::from([
        (left_id, LEFT_SOURCE.as_bytes().to_vec()),
        (right_id, right_source.as_bytes().to_vec()),
    ]);
    let languages = HashMap::from([(left_id, "rust"), (right_id, "rust")]);
    let context = RescueContext::new(
        &pairs,
        &fingerprints,
        &trees,
        &sources,
        &languages,
        CORE_FLOOR,
    );
    let mut overlap = OverlapMeasurer::new(&trees);
    let mut contents = ContentMeasurer::default();
    let direct_core = core_verdict(
        &fingerprints[LEFT_INDEX],
        &fingerprints[RIGHT_INDEX],
        &context,
        &mut overlap,
        &mut contents,
    );
    let (tally, stats) = run_shard(&mut pairs, &fingerprints, &trees, &sources, &languages);
    Ok(Measured {
        pair: pairs[LEFT_INDEX],
        tally,
        stats,
        core: direct_core,
    })
}

/// What one fixture pair must produce, measured directly and through the
/// rescue pass.
struct Case {
    /// The fixture's name, prefixed to every assertion.
    name: &'static str,
    /// The right endpoint's source; the left is always [`LEFT_SOURCE`].
    right_source: &'static str,
    /// Whether the direct core judgement accepts the aligned core.
    copy: bool,
    /// The contradiction the direct judgement reads.
    contradiction: ContentContradiction,
    /// Tree alignments the measurement pays for.
    alignments: u64,
    /// Why that many alignments is right.
    alignments_why: &'static str,
    /// Whether the pair keeps its measured overlap above the rescue floor.
    survives: bool,
    /// Pairs the rescue pass admits.
    rescued: u64,
    /// Pairs refused before alignment by a hard whole-endpoint contradiction.
    hard_content_skipped: u64,
    /// Pairs refused before alignment by the canonical core verdict.
    core_preflight_skipped: u64,
}

/// The three fixtures: a terminal operator change, a true edited copy and
/// a soft core refusal.
fn cases() -> [Case; 3] {
    [
        Case {
            name: "operator drift",
            right_source: OPERATOR_DRIFT_SOURCE,
            copy: false,
            contradiction: ContentContradiction::OperatorSubstitution,
            alignments: NO_ALIGNMENTS,
            alignments_why: "a terminal hard contradiction must not pay for tree alignment",
            survives: false,
            rescued: NO_RESCUES,
            hard_content_skipped: ONE_SKIP,
            core_preflight_skipped: NO_RESCUES,
        },
        Case {
            name: "copied extension",
            right_source: COPIED_EXTENSION_SOURCE,
            copy: true,
            contradiction: ContentContradiction::None,
            alignments: ONE_ALIGNMENT,
            alignments_why: "a true edited copy still reaches exact alignment",
            survives: true,
            rescued: ONE_RESCUE,
            hard_content_skipped: NO_RESCUES,
            core_preflight_skipped: NO_RESCUES,
        },
        // [FUSED-SHARED-SUBTREE-CORE-PREFLIGHT] An aligned core that fails
        // the canonical content verdict cannot be rescued even by high tree
        // overlap.
        Case {
            name: "soft core refusal",
            right_source: SOFT_REFUSAL_SOURCE,
            copy: false,
            contradiction: ContentContradiction::None,
            alignments: NO_ALIGNMENTS,
            alignments_why: "refused core avoids the tree DP",
            survives: false,
            rescued: NO_RESCUES,
            hard_content_skipped: NO_RESCUES,
            core_preflight_skipped: ONE_SKIP,
        },
    ]
}

/// [FUSED-SHARED-SUBTREE-HARD-CONTENT] A hard whole-endpoint contradiction
/// is terminal and pays for no alignment; a copied core aligns and
/// survives; a soft core refusal skips the exact alignment.
#[test]
fn direct_core_verdicts_cost_and_survive_as_documented() -> Result<(), String> {
    for case in cases() {
        let name = case.name;
        let Measured {
            pair,
            tally,
            stats,
            core,
        } = measure_pair(case.right_source)?;
        assert_eq!(core.copy, case.copy, "{name}: the direct core judgement");
        assert_eq!(core.evidence.contradiction, case.contradiction, "{name}");
        assert_eq!(
            stats.alignments, case.alignments,
            "{name}: {}",
            case.alignments_why
        );
        if case.survives {
            assert!(
                pair.shared_subtree_overlap >= crate::pair::SHARED_SUBTREE_MIN_OVERLAP,
                "{name}: the true copy keeps its measured overlap"
            );
        } else {
            assert_eq!(
                pair.shared_subtree_overlap.to_bits(),
                ZERO_OVERLAP.to_bits(),
                "{name}: the changed computation must not survive rescue"
            );
        }
        assert_eq!(tally.rescued, case.rescued, "{name}: rescue admissions");
        assert_eq!(
            tally.hard_content_skipped, case.hard_content_skipped,
            "{name}: hard-content refusals"
        );
        assert_eq!(
            tally.core_preflight_skipped, case.core_preflight_skipped,
            "{name}: core-preflight refusals"
        );
    }
    Ok(())
}

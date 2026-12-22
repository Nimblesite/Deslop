//! [FUSED-CONTENT-GATE-MEMO] One gate pass resolves repeated endpoints once.

use std::{collections::HashMap, path::PathBuf};

use super::*;
use crate::{
    ast::NormalizedNode,
    fingerprint::collect_fingerprints,
    lang::{rust_lang::PARSER, LanguageParser},
    state::FileRegistry,
};

const SOURCE: &str = "fn calculate(limit: u32) -> u32 { let mut sum = 0; for step in 0..limit { sum += step; } sum }";
const CHANGED_OPERATOR: &str = "fn calculate(limit: u32) -> u32 { let mut sum = 0; for step in 0..limit { sum -= step; } sum }";
const PATHS: [&str; 3] = ["first.rs", "second.rs", "third.rs"];
const EVERY_SUBTREE: usize = 1;
const RUST: &str = "rust";
const FIRST: usize = 0;
const SECOND: usize = 1;
const THIRD: usize = 2;
const EXACT: f64 = 1.0;
const NO_EMBEDDING: f64 = 0.0;
const EXPECTED_PAIRS: usize = 1;
const EXPECTED_REUSE: usize = 3;
/// A corpus many times wider than the three endpoints any test judges.
const WIDE_CORPUS: usize = 30;
const MISSING_ENDPOINT: &str = "gate endpoint is missing";
const EXACT_SCORE: super::super::PairScore = super::super::PairScore {
    structural: EXACT,
    token_jaccard: EXACT,
    embedding_cos: NO_EMBEDDING,
};

type GateCorpus = (
    Vec<NormalizedNode>,
    Vec<Fingerprint>,
    HashMap<FileId, Vec<u8>>,
    HashMap<FileId, &'static str>,
);

fn parsed_root(file_id: FileId, source: &str) -> Result<(NormalizedNode, Fingerprint), String> {
    let tree = PARSER
        .parse_and_normalize(source.as_bytes(), file_id)
        .map_err(|error| error.to_string())?;
    let found = collect_fingerprints(&tree, EVERY_SUBTREE)
        .into_iter()
        .max_by_key(|item| item.node_count)
        .ok_or("Rust gate fixture must have a root fingerprint")?;
    Ok((tree, found))
}

fn corpus_from(entries: &[(String, &str)]) -> Result<GateCorpus, String> {
    let mut registry = FileRegistry::new();
    let mut trees = Vec::with_capacity(entries.len());
    let mut fingerprints = Vec::with_capacity(entries.len());
    let mut sources = HashMap::new();
    let mut languages = HashMap::new();
    for (path, source) in entries {
        let file_id = registry.register(PathBuf::from(path));
        let (tree, found) = parsed_root(file_id, source)?;
        trees.push(tree);
        fingerprints.push(found);
        let _previous = sources.insert(file_id, source.as_bytes().to_vec());
        let _previous = languages.insert(file_id, RUST);
    }
    Ok((trees, fingerprints, sources, languages))
}

fn corpus() -> Result<GateCorpus, String> {
    let entries: Vec<(String, &str)> = PATHS
        .into_iter()
        .enumerate()
        .map(|(index, path)| {
            let source = if index == THIRD {
                CHANGED_OPERATOR
            } else {
                SOURCE
            };
            (path.to_owned(), source)
        })
        .collect();
    corpus_from(&entries)
}

fn candidate(
    left: usize,
    right: usize,
    fingerprints: &[Fingerprint],
) -> Result<CandidatePair, String> {
    let left_nodes = fingerprints
        .get(left)
        .ok_or("first gate fingerprint is missing")?
        .node_count;
    let right_nodes = fingerprints
        .get(right)
        .ok_or("second gate fingerprint is missing")?
        .node_count;
    Ok(CandidatePair {
        left,
        right,
        endpoint_node_counts: (left_nodes, right_nodes),
        lsh_only_node_floor: SHARED_SUBTREE_MIN_NODE_COUNT,
        lsh_only_min_jaccard: LSH_ONLY_MIN_JACCARD,
        fused_min_score: FUSED_THRESHOLD,
        shared_subtree_overlap: EXACT,
        verified_async_core: false,
        score: EXACT_SCORE,
    })
}

/// The pair `(left, right)` judged by the gate, beside the canonical content
/// measurement the verdict must agree with.
fn judged(
    left: usize,
    right: usize,
    corpus: &GateCorpus,
) -> Result<(GateVerdict, crate::content::ContentEvidence), String> {
    let (trees, fingerprints, sources, languages) = corpus;
    let pair = candidate(left, right, fingerprints)?;
    let verdict = verdict_for(&pair, fingerprints, trees, sources, languages)?;
    let canonical = crate::content::measure_pair_content_indexed(
        fingerprints.get(left).ok_or(MISSING_ENDPOINT)?,
        fingerprints.get(right).ok_or(MISSING_ENDPOINT)?,
        &crate::ast::tree_index_of(trees),
        sources,
        languages,
        false,
    );
    Ok((verdict, canonical))
}

#[test]
fn gate_reuses_frontiers_across_exact_content_edges() -> Result<(), String> {
    let (trees, fingerprints, sources, languages) = corpus()?;
    let mut pairs = vec![
        candidate(FIRST, SECOND, &fingerprints)?,
        candidate(FIRST, THIRD, &fingerprints)?,
        candidate(SECOND, THIRD, &fingerprints)?,
    ];
    let cache = ParseCache::new();
    let shared = GateShared::new(&pairs, &fingerprints, &trees, &sources, &languages, &cache);
    let mut gate = PairGate::new(&shared);
    pairs.retain(|pair| gate.admits(pair, &fingerprints));
    assert_eq!(pairs.len(), EXPECTED_PAIRS);
    assert_eq!(gate.content().hits(), EXPECTED_REUSE);
    assert_eq!(
        pairs
            .iter()
            .map(|pair| (pair.left, pair.right))
            .collect::<Vec<_>>(),
        [(FIRST, SECOND)]
    );
    Ok(())
}

// [FUSED-CONTENT-GATE-EXACT-FRONTIER] Equal authored frontiers need no
// rename or literal calculation to pass the canonical content floor.
#[test]
fn exact_frontier_route_matches_canonical_clearance() -> Result<(), String> {
    let corpus = corpus()?;
    let (verdict, canonical) = judged(FIRST, SECOND, &corpus)?;
    assert!(
        canonical.agreement >= EXACT,
        "exact authored positions agree"
    );
    assert!(canonical.clears(CONTENT_SUPPORT_FLOOR));
    assert_eq!(verdict.admitted(), canonical.clears(CONTENT_SUPPORT_FLOOR));
    assert_eq!(verdict.route(), "exact_frontier");
    Ok(())
}

// [FUSED-CONTENT-GATE-EXACT-FRONTIER] A changed operation must retain
// full content evidence and the canonical refusal route.
#[test]
fn changed_operator_stays_measured_and_refused() -> Result<(), String> {
    let corpus = corpus()?;
    let (verdict, canonical) = judged(FIRST, THIRD, &corpus)?;
    assert_eq!(verdict.route(), "measured");
    assert_eq!(verdict.admitted(), canonical.clears(CONTENT_SUPPORT_FLOOR));
    assert!(!verdict.admitted(), "a changed operator remains refused");
    Ok(())
}

fn verdict_for(
    pair: &CandidatePair,
    fingerprints: &[Fingerprint],
    trees: &dyn crate::ast::TreeSource,
    sources: &HashMap<FileId, Vec<u8>>,
    languages: &HashMap<FileId, &'static str>,
) -> Result<GateVerdict, String> {
    let cache = ParseCache::new();
    let shared = GateShared::new(
        std::slice::from_ref(pair),
        fingerprints,
        trees,
        sources,
        languages,
        &cache,
    );
    let mut gate = PairGate::new(&shared);
    Ok(gate_verdict(
        pair,
        fingerprints.get(pair.left).ok_or(MISSING_ENDPOINT)?,
        fingerprints.get(pair.right).ok_or(MISSING_ENDPOINT)?,
        &mut gate,
    ))
}

/// Distinct endpoints `gate`'s memos hold facts for
/// ([FUSED-CONTENT-GATE-MEMO-SPARSE]).
fn memo_endpoints(
    gate: &PairGate<'_, std::collections::hash_map::RandomState>,
) -> std::collections::BTreeSet<usize> {
    gate.authored_scope
        .held()
        .chain(gate.literal_bound.held())
        .collect()
}

/// Every subtree fingerprint of the corpus trees, after the three roots, so
/// the gate runs over a corpus far wider than the pairs it judges.
fn widened(corpus: &GateCorpus) -> Vec<Fingerprint> {
    let (trees, roots, _, _) = corpus;
    roots
        .iter()
        .cloned()
        .chain(
            trees
                .iter()
                .flat_map(|tree| collect_fingerprints(tree, EVERY_SUBTREE)),
        )
        .collect()
}

#[test]
fn gate_memos_hold_only_the_endpoints_they_judged() -> Result<(), String> {
    let corpus = corpus()?;
    let fingerprints = widened(&corpus);
    let (trees, _, sources, languages) = &corpus;
    let pairs = [
        candidate(FIRST, SECOND, &fingerprints)?,
        candidate(FIRST, THIRD, &fingerprints)?,
    ];
    let cache = ParseCache::new();
    let shared = GateShared::new(&pairs, &fingerprints, trees, sources, languages, &cache);
    let mut gate = PairGate::new(&shared);
    assert!(
        memo_endpoints(&gate).is_empty(),
        "a fresh gate holds no facts"
    );
    let admitted: Vec<bool> = pairs
        .iter()
        .map(|pair| gate.admits(pair, &fingerprints))
        .collect();
    assert_eq!(admitted, [true, false]);
    assert!(
        fingerprints.len() >= WIDE_CORPUS,
        "{} fingerprints",
        fingerprints.len()
    );
    let held = memo_endpoints(&gate);
    assert!(
        held.iter()
            .all(|index| [FIRST, SECOND, THIRD].contains(index)),
        "memo holds unjudged endpoints: {held:?}"
    );
    assert!(
        held.contains(&THIRD),
        "the changed endpoint was judged: {held:?}"
    );
    Ok(())
}

/// Carried-literal source A (long string dominates the endpoint).
const CARRIED_A: &str = "fn query_a() -> &'static str { \"SELECT id, name, email, created_at FROM users WHERE active = true AND org_id = 1 ORDER BY id\" }";
/// Carried-literal source B (near-copy of A: one digit changed).
const CARRIED_B: &str = "fn query_b() -> &'static str { \"SELECT id, name, email, created_at FROM users WHERE active = true AND org_id = 2 ORDER BY id\" }";
/// Carried-literal source C (completely different SQL text).
const CARRIED_C: &str = "fn query_c() -> &'static str { \"DELETE FROM audit_events WHERE retention_days < 30 AND archived_at IS NOT NULL LIMIT 500\" }";
/// Two adjacent functions in one file to exercise `AuthoredScopeMemo` one-vs-many.
const TWO_FUNCTIONS: &str = "fn alpha(x: u32) -> u32 { x + 1 }\nfn beta(y: u32) -> u32 { y + 2 }\n";

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] `LiteralBoundMemo` and
/// `AuthoredScopeMemo` are pure functions of each pair: judging the same pairs
/// in forward order, reversed order, and single-pair fresh-gate isolation must
/// produce identical routes and admission booleans.
#[test]
fn literal_bound_and_authored_scope_memos_are_order_and_subset_invariant() -> Result<(), String> {
    let entries: Vec<(String, &str)> = [CARRIED_A, CARRIED_B, CARRIED_C, TWO_FUNCTIONS, SOURCE]
        .into_iter()
        .enumerate()
        .map(|(idx, src)| (format!("memo_{idx}.rs"), src))
        .collect();
    let (trees, fingerprints, sources, languages) = corpus_from(&entries)?;
    let pairs = vec![
        candidate(0, 1, &fingerprints)?,
        candidate(0, 2, &fingerprints)?,
        candidate(1, 2, &fingerprints)?,
        candidate(3, 4, &fingerprints)?,
        candidate(0, 4, &fingerprints)?,
    ];
    let cache = ParseCache::new();
    let shared = GateShared::new(&pairs, &fingerprints, &trees, &sources, &languages, &cache);

    let judge_all = |order: &[usize]| -> Result<Vec<(usize, &'static str, bool)>, String> {
        let mut gate = PairGate::new(&shared);
        let mut out = Vec::with_capacity(order.len());
        for &idx in order {
            let pair = pairs.get(idx).ok_or("pair index out of range")?;
            let left = fingerprints.get(pair.left).ok_or(MISSING_ENDPOINT)?;
            let right = fingerprints.get(pair.right).ok_or(MISSING_ENDPOINT)?;
            let verdict = gate_verdict(pair, left, right, &mut gate);
            out.push((idx, verdict.route(), verdict.admitted()));
        }
        out.sort_unstable_by_key(|&(idx, _, _)| idx);
        Ok(out)
    };

    let forward_order: Vec<usize> = (0..pairs.len()).collect();
    let reverse_order: Vec<usize> = (0..pairs.len()).rev().collect();
    let forward = judge_all(&forward_order)?;
    let reversed = judge_all(&reverse_order)?;
    let isolated: Vec<(usize, &'static str, bool)> = (0..pairs.len())
        .map(|idx| -> Result<_, String> {
            let single = judge_all(&[idx])?;
            single
                .into_iter()
                .next()
                .ok_or_else(|| "single-pair judgment empty".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;

    assert_eq!(
        forward, reversed,
        "forward vs reversed memo verdicts diverged"
    );
    assert_eq!(
        forward, isolated,
        "batched vs fresh-gate memo verdicts diverged"
    );
    // Pin that the fixture actually exercised literal_bound refusal AND admission.
    assert!(
        forward
            .iter()
            .any(|&(_, route, admitted)| route == "literal_bound" && !admitted),
        "fixture must exercise LiteralBoundMemo refusal: {forward:?}"
    );
    assert!(
        forward.iter().any(|&(_, _, admitted)| admitted),
        "fixture must exercise an admitted pair: {forward:?}"
    );
    Ok(())
}

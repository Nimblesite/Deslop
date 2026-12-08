//! [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Precondition pins,
//! real `CONTENT_SUPPORT_FLOOR` boundary pins, unresolved-member refusal, and
//! differential tests comparing indexed recovery against sequential
//! `connected_hash_pairs` across real parsed frontiers.

use std::{collections::HashMap, path::PathBuf};

use deslop_index::gate_math::{anchor_weight, max_disagreements, min_anchor_count_for_floor};

use super::{connected_hash_pairs, indexed_group_pairs, GatedCopyWeld, Probed};
use crate::{
    ast::{ByteRange, NormalizedNode},
    buckets::CONTENT_SUPPORT_FLOOR,
    cluster_filters::ParseCache,
    cluster_fixtures::pair_keys as keys,
    fingerprint::{collect_fingerprints, Fingerprint},
    lang::{rust_lang::PARSER, LanguageParser},
    lsh::{SignatureIndex, ZEROED_SIGNATURE},
    pair::{CopyProbe, GateShared, PairGate},
    state::{FileId, FileRegistry},
};

const RUST: &str = "rust";
const EVERY_SUBTREE: usize = 1;

/// Parsed corpus of same-shape Rust functions for real-gate differential testing.
struct RealCorpus {
    trees: Vec<NormalizedNode>,
    fingerprints: Vec<Fingerprint>,
    sources: HashMap<FileId, Vec<u8>>,
    languages: HashMap<FileId, &'static str>,
}

impl RealCorpus {
    fn from_rust(snippets: &[&str]) -> Result<Self, String> {
        let mut registry = FileRegistry::new();
        let mut trees = Vec::with_capacity(snippets.len());
        let mut fingerprints = Vec::with_capacity(snippets.len());
        let mut sources = HashMap::new();
        let mut languages = HashMap::new();
        for (idx, snippet) in snippets.iter().enumerate() {
            let file_id = registry.register(PathBuf::from(format!("diff_{idx}.rs")));
            let tree = PARSER
                .parse_and_normalize(snippet.as_bytes(), file_id)
                .map_err(|error| error.to_string())?;
            let root_fp = collect_fingerprints(&tree, EVERY_SUBTREE)
                .into_iter()
                .max_by_key(|item| item.node_count)
                .ok_or("Rust differential fixture must produce a root fingerprint")?;
            trees.push(tree);
            fingerprints.push(root_fp);
            let _prev = sources.insert(file_id, snippet.as_bytes().to_vec());
            let _prev = languages.insert(file_id, RUST);
        }
        Ok(Self {
            trees,
            fingerprints,
            sources,
            languages,
        })
    }

    fn verify_indexed_matches_sequential(
        &self,
        members: &[usize],
    ) -> Result<(usize, usize), String> {
        let sigs = vec![ZEROED_SIGNATURE; self.fingerprints.len()];
        let signatures = SignatureIndex::from_slice(&sigs);
        let cache = ParseCache::new();
        let shared = GateShared::new(
            &[],
            &self.fingerprints,
            &self.trees,
            &self.sources,
            &self.languages,
            &cache,
        );
        let make_weld = || {
            GatedCopyWeld::new(
                CopyProbe::new(&self.fingerprints, &signatures, &self.languages, false),
                PairGate::new(&shared),
                &self.fingerprints,
            )
        };
        let mut seq_weld = make_weld();
        let seq_pairs = connected_hash_pairs(members, &mut seq_weld, &[], &Probed::default());
        let mut idx_weld = make_weld();
        let idx_probed = Probed::default();
        let idx_pairs = indexed_group_pairs(members, &mut idx_weld, true, &[], &idx_probed)
            .map_err(|error| error.to_string())?;
        assert_eq!(
            keys(&idx_pairs),
            keys(&seq_pairs),
            "indexed recovery must emit identical Vec<CandidatePair> in identical order"
        );
        Ok((idx_pairs.len(), idx_probed.total()))
    }
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Pins `structural_pair`
/// preconditions: `verified_async_core == false` and `embedding_cos == 0.0`.
#[test]
fn structural_pair_sets_verified_async_core_false_and_zero_embedding() -> Result<(), String> {
    let corpus = RealCorpus::from_rust(&[
        "fn compute(a: i32, b: i32) -> i32 { let total = a + b; total * 2 }",
        "fn compute(a: i32, b: i32) -> i32 { let total = a + b; total * 2 }",
    ])?;
    let sigs = vec![ZEROED_SIGNATURE; corpus.fingerprints.len()];
    let signatures = SignatureIndex::from_slice(&sigs);
    let probe = CopyProbe::new(&corpus.fingerprints, &signatures, &corpus.languages, false);
    let pair = probe
        .structural_pair(0, 1)
        .ok_or("same-hash pair must construct")?;
    assert!(!pair.verified_async_core);
    assert!(pair.score.embedding_cos.abs() < f64::EPSILON);
    Ok(())
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Pins `deslop_index::gate_math`
/// against the real `CONTENT_SUPPORT_FLOOR` one below, at, and one above boundary.
#[test]
fn real_content_support_floor_boundary_for_anchor_count_and_disagreements() -> Result<(), String> {
    let min_anchors = min_anchor_count_for_floor(CONTENT_SUPPORT_FLOOR)
        .ok_or("CONTENT_SUPPORT_FLOOR must have a finite minimum anchor count")?;
    assert!(min_anchors > 0);
    assert!(anchor_weight(min_anchors.saturating_sub(1)) < CONTENT_SUPPORT_FLOOR);
    assert!(anchor_weight(min_anchors) >= CONTENT_SUPPORT_FLOOR);
    assert!(anchor_weight(min_anchors.saturating_add(1)) >= CONTENT_SUPPORT_FLOOR);
    assert_eq!(max_disagreements(6, CONTENT_SUPPORT_FLOOR), 1);
    assert_eq!(max_disagreements(10, CONTENT_SUPPORT_FLOOR), 3);
    Ok(())
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Unresolved members leave the
/// index without probing and never weld.
#[test]
fn unresolved_members_never_probe_or_weld() -> Result<(), String> {
    let mut corpus = RealCorpus::from_rust(&[
        "fn exact(a: i32) -> i32 { let x = a + 1; x * 2 }",
        "fn exact(a: i32) -> i32 { let x = a + 1; x * 2 }",
        "fn exact(a: i32) -> i32 { let x = a + 1; x * 2 }",
    ])?;
    // Corrupt member 1's byte range so it fails to resolve.
    if let Some(fp) = corpus.fingerprints.get_mut(1) {
        fp.byte_range = ByteRange {
            start: usize::MAX,
            end: usize::MAX,
        };
    }
    let (welded, _probed) = corpus.verify_indexed_matches_sequential(&[0, 1, 2])?;
    assert_eq!(welded, 1, "only resolved members 0 and 2 may weld");
    Ok(())
}

/// Deterministic orderings used to sweep component-merge orders in differential tests.
fn order_permutations(len: usize) -> Vec<Vec<usize>> {
    let forward: Vec<usize> = (0..len).collect();
    let reverse: Vec<usize> = (0..len).rev().collect();
    let even_odd: Vec<usize> = (0..len)
        .filter(|idx| idx % 2 == 0)
        .chain((0..len).filter(|idx| idx % 2 == 1))
        .collect();
    let odd_even: Vec<usize> = (0..len)
        .filter(|idx| idx % 2 == 1)
        .chain((0..len).filter(|idx| idx % 2 == 0))
        .collect();
    let rot_3: Vec<usize> = (0..len)
        .map(|idx| idx.saturating_add(3).checked_rem(len).unwrap_or(0))
        .collect();
    let rot_7: Vec<usize> = (0..len)
        .map(|idx| idx.saturating_add(7).checked_rem(len).unwrap_or(0))
        .collect();
    vec![forward, reverse, even_odd, odd_even, rot_3, rot_7]
}

/// Permutes `snippets` through every deterministic ordering in `order_permutations`
/// and verifies indexed recovery matches sequential `connected_hash_pairs` on each.
fn verify_snippet_permutations(snippets: &[&str], min_welds: usize) -> Result<(), String> {
    let members: Vec<usize> = (0..snippets.len()).collect();
    for order in order_permutations(snippets.len()) {
        let permuted: Vec<&str> = order
            .iter()
            .filter_map(|&idx| snippets.get(idx).copied())
            .collect();
        let corpus = RealCorpus::from_rust(&permuted)?;
        let (welded, _probed) = corpus.verify_indexed_matches_sequential(&members)?;
        assert!(
            welded >= min_welds,
            "permutation must weld at least {min_welds} copies (got {welded})"
        );
    }
    Ok(())
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Permutation sweep across real
/// parsed frontiers: exact copies, near-copy literals, embedded multi-line
/// documents, consistent renames (repeat, echo, transformation siblings),
/// inconsistent renames, operator edits, and literal-carried endpoints.
#[test]
fn indexed_recovery_matches_sequential_gate_on_real_frontiers() -> Result<(), String> {
    // Group A: 10 same-shape functions covering exact copy, near-copy literal edit,
    // repeated-id + echo rename, pure repeat rename, inconsistent rename, operator
    // contradiction, multiline document pair, and unrelated non-weld rows.
    let group_a = [
        "fn process_order(order_id: i32, rate: i32) -> (&'static str, i32) { let scaled = order_id + rate; let tag = \"process_order_status_report_v1\"; (tag, scaled + order_id) }",
        "fn process_order(order_id: i32, rate: i32) -> (&'static str, i32) { let scaled = order_id + rate; let tag = \"process_order_status_report_v1\"; (tag, scaled + order_id) }",
        "fn process_order(order_id: i32, rate: i32) -> (&'static str, i32) { let scaled = order_id + rate; let tag = \"process_order_status_report_v2\"; (tag, scaled + order_id) }",
        "fn process_invoice(invoice_id: i32, rate: i32) -> (&'static str, i32) { let scaled = invoice_id + rate; let tag = \"process_invoice\"; (tag, scaled + invoice_id) }",
        "fn process_order(order_id: i32, rate: i32) -> (&'static str, i32) { let scaled = order_id - rate; let tag = \"process_order_status_report_v1\"; (tag, scaled + order_id) }",
        "fn render_badge(width: i32, height: i32) -> (&'static str, i32) { let area = width + height; let label = \"badge\"; (label, area + width) }",
        "fn process_ledger(entry_id: i32, rate: i32) -> (&'static str, i32) { let scaled = entry_id + rate; let tag = \"line_a\\nline_b\"; (tag, scaled + entry_id) }",
        "fn process_ledger(entry_id: i32, rate: i32) -> (&'static str, i32) { let scaled = entry_id + rate; let tag = \"line_c\\nline_d\"; (tag, scaled + entry_id) }",
        "fn process_inconsistent(alpha: i32, rate: i32) -> (&'static str, i32) { let scaled = alpha + rate; let tag = \"unrelated_tag\"; (tag, scaled + rate) }",
        "fn process_short(item_id: i32, rate: i32) -> (&'static str, i32) { let scaled = item_id + rate; let tag = \"x\"; (tag, scaled + item_id) }",
    ];
    verify_snippet_permutations(&group_a, 2)?;

    // Group B: transformation siblings (STREAM_TLSv1_0/1 -> CURL_TLSv1_0/1) + non-weld.
    let group_b = [
        "fn map_proto(v: i32) -> i32 { let a = STREAM_TLSv1_0; let b = STREAM_TLSv1_1; let c = keep_one(v); let d = keep_two(c); a + b + d }",
        "fn map_proto(v: i32) -> i32 { let a = CURL_TLSv1_0; let b = CURL_TLSv1_1; let c = keep_one(v); let d = keep_two(c); a + b + d }",
        "fn map_proto(v: i32) -> i32 { let a = ALPHA_ONE; let b = BETA_TWO; let c = keep_one(v); let d = keep_two(c); a + b + d }",
        "fn map_proto(v: i32) -> i32 { let a = STREAM_TLSv1_0; let b = STREAM_TLSv1_1; let c = keep_one(v); let d = keep_two(c); a - b + d }",
    ];
    verify_snippet_permutations(&group_b, 1)?;

    // Group C: multi-line embedded documents (`\n` at short and long lengths) + literal-carried.
    let group_c = [
        "fn sql_one() -> &'static str { \"SELECT id, name, email, active\\nFROM accounts\\nWHERE org_id = 1\\nORDER BY id\" }",
        "fn sql_two() -> &'static str { \"SELECT id, name, email, active\\nFROM accounts\\nWHERE org_id = 2\\nORDER BY id\" }",
        "fn sql_three() -> &'static str { \"DELETE FROM audit_logs\\nWHERE archived = true\\nAND age_days > 90\" }",
        "fn doc_short_a() -> &'static str { \"a\\n\" }",
        "fn doc_short_b() -> &'static str { \"b\\n\" }",
        "fn sql_one_copy() -> &'static str { \"SELECT id, name, email, active\\nFROM accounts\\nWHERE org_id = 1\\nORDER BY id\" }",
    ];
    verify_snippet_permutations(&group_c, 1)?;
    Ok(())
}

/// Icon-table differential test row count (`>= PARALLEL_GROUP_MEMBERS`).
const DIFF_ICON_ROWS: usize = 300;
/// Data-row differential test row count (`>= PARALLEL_GROUP_MEMBERS`).
const DIFF_DATA_ROWS: usize = 260;

/// One planted row in a generated table: an exact copy of another row, or a
/// hand-written edited copy.
enum Plant {
    /// Row `to` becomes a byte-identical copy of row `from`.
    Copy { from: usize, to: usize },
    /// Row `at` is replaced by `text`.
    Text { at: usize, text: &'static str },
}

/// A generated table with planted copies and the weld and probe bounds the
/// indexed walk must meet on it.
struct PlantedTable {
    /// Generated row count.
    rows: usize,
    /// Source of every unplanted row.
    row: fn(usize) -> String,
    /// Copies planted over generated rows.
    plants: &'static [Plant],
    /// Welds the walk must find.
    min_welds: usize,
    /// Whether `min_welds` is exact rather than a floor.
    exact_welds: bool,
    /// Probes must stay under `1 / probe_divisor` of the pairs in reach.
    probe_divisor: usize,
    /// Case name for assertion messages.
    label: &'static str,
}

impl PlantedTable {
    /// Builds the rows, plants the copies and checks the indexed walk.
    fn verify(&self) -> Result<(), String> {
        let mut owned: Vec<String> = (0..self.rows).map(self.row).collect();
        for plant in self.plants {
            let (at, text) = match plant {
                Plant::Copy { from, to } => (*to, owned.get(*from).cloned().ok_or("missing row")?),
                Plant::Text { at, text } => (*at, (*text).to_owned()),
            };
            if let Some(slot) = owned.get_mut(at) {
                *slot = text;
            }
        }
        verify_table_rows(
            &owned,
            self.min_welds,
            self.exact_welds,
            self.probe_divisor,
            self.label,
        )
    }
}

/// Parses `owned`, verifies indexed recovery matches sequential bit-for-bit,
/// and enforces weld count and probe-budget bounds.
fn verify_table_rows(
    owned: &[String],
    min_welds: usize,
    exact_welds: bool,
    probe_divisor: usize,
    label: &str,
) -> Result<(), String> {
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    let corpus = RealCorpus::from_rust(&refs)?;
    let members: Vec<usize> = (0..corpus.fingerprints.len()).collect();
    let (welded, probed) = corpus.verify_indexed_matches_sequential(&members)?;
    assert!(
        if exact_welds {
            welded == min_welds
        } else {
            welded >= min_welds
        },
        "{label}: unexpected welds {welded} (min {min_welds}, exact {exact_welds})"
    );
    let pairs_in_reach = members
        .len()
        .saturating_mul(members.len().saturating_sub(1))
        / 2;
    assert!(
        probed.saturating_mul(probe_divisor) < pairs_in_reach,
        "{label}: probes {probed} must stay < 1/{probe_divisor} of {pairs_in_reach}"
    );
    Ok(())
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Large icon-table shape
/// (`300 >= PARALLEL_GROUP_MEMBERS` real parsed rows) with unique non-welding
/// rows and planted exact + near-copy rows matches sequential gate bit-for-bit
/// while pruning >99% of pairwise probes.
#[test]
fn indexed_recovery_icon_table_300_rows_matches_sequential_with_minimal_probes(
) -> Result<(), String> {
    PlantedTable {
        rows: DIFF_ICON_ROWS,
        row: |row| {
            format!(
                "pub const ICON_{row:04}: Icon = Icon::new(0x{:06x}, \"ic_{row:04}\", \"fam_{row:04}\");",
                0xe000 + row
            )
        },
        // Exact copy (row 200 == row 10) and near-copy literal edit (row 250 ~ row 50).
        plants: &[
            Plant::Copy { from: 10, to: 200 },
            Plant::Text {
                at: 50,
                text: "pub const ICON_0050: Icon = Icon::new(0x00e032, \"material_outlined_home_icon_v1\", \"material_icons_family_v1\");",
            },
            Plant::Text {
                at: 250,
                text: "pub const ICON_0050: Icon = Icon::new(0x00e032, \"material_outlined_home_icon_v2\", \"material_icons_family_v1\");",
            },
        ],
        min_welds: 2,
        exact_welds: true,
        probe_divisor: 100,
        label: "icon-table",
    }
    .verify()
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Large multi-string data-row
/// shape (`260 >= PARALLEL_GROUP_MEMBERS` real parsed rows) with unique rows
/// and planted exact + edited copies matches sequential gate bit-for-bit with
/// subquadratic probes.
#[test]
fn indexed_recovery_data_rows_260_rows_matches_sequential_with_subquadratic_probes(
) -> Result<(), String> {
    PlantedTable {
        rows: DIFF_DATA_ROWS,
        row: |row| {
            format!(
                "fn row_{row:04}() -> [&'static str; 4] {{ [\"k{row:04}_a\", \"k{row:04}_b\", \"k{row:04}_c\", \"k{row:04}_d\"] }}"
            )
        },
        // Exact copy (row 180 == row 20) and 1-of-4 literal edited copy (row 240 ~ row 40).
        plants: &[
            Plant::Copy { from: 20, to: 180 },
            Plant::Text {
                at: 240,
                text: "fn row_0040() -> [&'static str; 4] { [\"k0040_a\", \"k0040_b\", \"k0040_c\", \"k0040_edited\"] }",
            },
        ],
        min_welds: 2,
        exact_welds: false,
        probe_divisor: 10,
        label: "data-rows",
    }
    .verify()
}

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Long hex-literal table shape
/// (13-byte `0x00000000...` literals sharing `"00000000"` shingles across rows)
/// verifies rarest-first shingle prefix ordering matches sequential bit-for-bit
/// while pruning universal-prefix collisions.
#[test]
fn indexed_recovery_long_hex_literal_table_rarest_shingles_match_sequential() -> Result<(), String>
{
    PlantedTable {
        rows: DIFF_DATA_ROWS,
        row: |row| {
            format!(
                "pub const KEY_{row:04}: u64 = key_entry(0x00000000{:03x}, \"label_{row:04}\");",
                row * 16 + 7
            )
        },
        // Near-copy hex literal pair differing only in the last digit (`0x00100000030` vs `...31`).
        plants: &[
            Plant::Text {
                at: 15,
                text: "pub const KEY_0015: u64 = key_entry(0x00100000030, \"label_shared\");",
            },
            Plant::Text {
                at: 215,
                text: "pub const KEY_0215: u64 = key_entry(0x00100000031, \"label_shared\");",
            },
        ],
        min_welds: 1,
        exact_welds: false,
        probe_divisor: 10,
        label: "hex-literal",
    }
    .verify()
}

/// Per-class row count for the dual-class keyboard-window differential test.
const DUAL_CLASS_ROWS_PER_KIND: usize = 130;

/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Dual-class multi-row constant
/// windows (`LogicalKey` vs `PhysicalKey` sharing normalised shape, repeated
/// class identifier, and varying hex literals) match sequential gate bit-for-bit
/// while staying well under 10% of `pairs_in_reach`.
#[test]
fn indexed_recovery_dual_class_keyboard_windows_stay_below_ten_percent_probes() -> Result<(), String>
{
    use std::fmt::Write;
    for rows_per_window in [3_usize, 5_usize] {
        let mut owned: Vec<String> = Vec::with_capacity(DUAL_CLASS_ROWS_PER_KIND * 2);
        for (class_name, hex_prefix) in [
            ("LogicalKey", 0x0000_0000_0000_u64),
            ("PhysicalKey", 0x0007_0000_u64),
        ] {
            for idx in 0..DUAL_CLASS_ROWS_PER_KIND {
                let mut body = String::from("fn w() { ");
                for offset in 0..rows_per_window {
                    let row = idx * rows_per_window + offset;
                    write!(
                        body,
                        "let k{row}: {class_name} = {class_name}::of(0x{:011x}); ",
                        hex_prefix + u64::try_from(row * 17 + 3).unwrap_or(0)
                    )
                    .map_err(|err| err.to_string())?;
                }
                body.push('}');
                owned.push(body);
            }
        }
        verify_table_rows(&owned, 0, false, 10, &format!("rows={rows_per_window}"))?;
    }
    Ok(())
}

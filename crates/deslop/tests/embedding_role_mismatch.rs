//! E2E regression for GH #119 [CLONE-NOISE-EMBEDDING-ROLE-MISMATCH] on
//! Dart ([LANG-CAND-DART]) and Python.
//!
//! The embedding pass can pair two snippets that share a topic vocabulary
//! but live in structurally incompatible constructs — a reusable helper
//! *class* and a top-level function (Dart) or a constructor-storage *test
//! method* (Python). Such a pair reaches `structural=0.00`,
//! `embedding_cos>=0.80`, and would surface as "Same behavior, different
//! code" even though a class definition and a function have no safe
//! shared extraction.
//!
//! This proves the role-compatibility gate is wired for each grammar:
//! the gate re-parses each member and resolves its enclosing construct
//! via the language's node kinds (Dart: `class_declaration` /
//! `function_declaration`). Dart previously bypassed every re-parse
//! filter (`grammar_for` had no Dart arm), so the gate could never
//! engage.
//!
//! The contract itself lives in [`crate::common::role_gate`], which every
//! language's suite shares: a per-suite copy would let one language drift
//! into asserting less than another, which is how a gate comes to be
//! covered in four places and enforced in none. What is per language is
//! data there — the fixtures, and the source markers that name each role.
//!
//! Determinism: the in-process [`MockOllama`] embeds each snippet to a
//! signed feature hash of its distinct 5-byte shingles (GH #369, replacing
//! the length-residue vector of GH #366), so cosine tracks *lexical*
//! overlap and the near-identical role-mismatch pair clears the embedding
//! floor on its own. The same-role pair is genuinely Type-4 — same
//! behaviour, different text — which no content statistic can measure, so
//! the test declares that ground truth with
//! [`MockOllama::spawn_semantic`]: snippets naming either function are
//! behaviour-equivalent, which lifts their cosine above the floor while
//! unrelated snippets keep their honest shingle cosine.

use anyhow::Result;

use crate::{common::role_gate::*, mock_ollama::MockOllama};

// GH #119 acceptance, per language: an embedding-dominant pair whose
// members have different top-level roles must NOT surface.
#[test]
fn class_function_role_mismatch_does_not_surface() -> Result<()> {
    let server = MockOllama::spawn()?;
    for case in ROLE_GATE_CASES {
        assert_role_mismatch_is_suppressed(case, server.endpoint())?;
    }
    Ok(())
}

// GH #119 guard against over-suppression, per language: two genuinely
// behaviour-equivalent FUNCTIONS (recursive vs iterative sum) share one
// top-level role, so the role gate must NOT hide them.
#[test]
fn same_role_function_pair_still_surfaces() -> Result<()> {
    for case in ROLE_GATE_CASES {
        let server = MockOllama::spawn_semantic(&[case.semantic_group])?;
        assert_same_role_pair_surfaces(case, server.endpoint())?;
    }
    Ok(())
}

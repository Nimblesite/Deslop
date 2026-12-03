//! JavaScript language-feature E2E tests ([LANG-CAND-JAVASCRIPT],
//! [PIPELINE-NORMALIZE-AST]).
//!
//! Each fixture is a renamed clone built around one JavaScript feature —
//! classes, async/await, generators, template and tagged-template literals,
//! optional chaining, destructuring, and regex literals — proving the
//! feature parses through `tree-sitter-javascript` and that identifier and
//! literal normalisation keeps the clone detectable across the rename. The
//! bucket asserted for each follows [FUSED-CONTENT-GATE]: measured
//! content evidence decides. A rename whose surviving content corroborates
//! its identifier mapping reaches the act-now `nearly_identical` bucket.
//! `js-classes` is the maximal case ([REPAIR-RENAME-LITERAL-ECHO], #409):
//! a total, repeated bijection
//! (`balance -> funds`, `amount -> value`, `deposit -> credit`) whose
//! literals *echo* the same substitutions byte for byte — the rename done
//! thoroughly is proof of copying, not disagreement, so the pair renders
//! `nearly_identical` even though almost no position is byte-equal.

use anyhow::Result;

use crate::common::*;

/// `min-nodes` every feature fixture in this file is scanned at.
const FEATURE_MIN_NODES: u32 = 8;

/// One renamed clone per JavaScript feature, and what each proves.
const FEATURE_CLONES: [ClonedPair; 8] = [
    // Account/Wallet is one algorithm under two vocabularies: every
    // identifier substitutes consistently and with repetition, and three
    // of the four string literals transform by exactly those
    // substitutions ("amount must be positive" -> "value must be
    // positive" echoes `amount -> value`). Before #409 the blind literal
    // count read those echoes as disproof and demoted the pair to
    // `structural_only` — a false negative on a textbook Type-2 clone.
    cloned_pair("js-classes", FEATURE_MIN_NODES, ["account.js", "wallet.js"]),
    cloned_pair(
        "js-async",
        FEATURE_MIN_NODES,
        ["fetch_team.js", "fetch_user.js"],
    ),
    cloned_pair(
        "js-generators",
        FEATURE_MIN_NODES,
        ["range_gen.js", "walk_gen.js"],
    ),
    // Anchor-rich by the module contract above: every template chunk
    // ("Hello ", " totalling ", " dollars has shipped.", …) survives the
    // rename verbatim, and `firstName`/`lastName`/`id`/`total`/
    // `trackingUrl`/`email` map through one substitution. That is a proven
    // Type-2 rename, so [FUSED-CONTENT-GATE] must keep it out of the
    // demoted bucket — the exact promotion the content gate exists to make.
    cloned_pair(
        "js-template-literals",
        FEATURE_MIN_NODES,
        ["render_email.js", "render_receipt.js"],
    ),
    cloned_pair(
        "js-tagged-templates",
        FEATURE_MIN_NODES,
        ["group_query.js", "user_query.js"],
    ),
    // Anchor-rich: `3000`, `5` and "default" are preserved, and so is every
    // accessed property name (`network`, `timeout`, `retries`, `max`,
    // `meta`, `name`, `trim`) — only the bound locals are renamed. Pooled
    // content agreement therefore vouches for the pair; no literal-count
    // threshold is involved ([FUSED-CONTENT-GATE] deleted the
    // anchor floor).
    cloned_pair(
        "js-optional-chaining",
        FEATURE_MIN_NODES,
        ["read_config.js", "read_options.js"],
    ),
    cloned_pair(
        "js-destructuring",
        FEATURE_MIN_NODES,
        ["build_point.js", "build_vertex.js"],
    ),
    cloned_pair(
        "js-regex",
        FEATURE_MIN_NODES,
        ["validate_email.js", "validate_handle.js"],
    ),
];

// Implements [FUSED-CONTENT-GATE] for every feature above: each renamed
// pair is admitted as a byte-distinct, act-now `nearly_identical` clone.
#[test]
fn javascript_feature_renamed_clones_are_proven_renames() -> Result<()> {
    assert_renamed_pairs(&FEATURE_CLONES)
}

//! JSX / TSX component E2E tests ([LANG-CAND-JAVASCRIPT],
//! [LANG-CAND-TYPESCRIPT], [PIPELINE-NORMALIZE-AST]).
//!
//! React-style components exercise the JSX paths of both grammars: the TSX
//! grammar (`.tsx`) and the JSX path of the plain JavaScript grammar
//! (`.jsx`). Renamed components must still cluster, JSX text and HTML
//! entities must collapse to literals so entity-vs-text differences do not
//! leak into the clone shape, and two genuinely different components must
//! not be merged.

use anyhow::Result;

use crate::common::*;

/// `min-nodes` the two renamed-component fixtures share.
const COMPONENT_MIN_NODES: u32 = 10;
/// `min-nodes` the entity-invariance fixture, a smaller pair, is scanned at.
const ENTITY_MIN_NODES: u32 = 8;
/// `min-nodes` the unrelated-components control is scanned at.
const UNRELATED_MIN_NODES: u32 = 10;
/// Files the unrelated-components control holds: both analysed, neither cloned.
const UNRELATED_FILES: u64 = 2;

/// The renamed component pairs, and what each proves.
const COMPONENT_CLONES: [ClonedPair; 3] = [
    // Two `.tsx` components with identical JSX structure (typed props,
    // conditional className, list rendering) but renamed throughout.
    cloned_pair(
        "jsx-tsx-components",
        COMPONENT_MIN_NODES,
        ["TeamPanel.tsx", "UserPanel.tsx"],
    ),
    // A `.js` component and a `.jsx` component with the same card markup,
    // renamed: the plain-JS grammar parses JSX, and both are the
    // `javascript` language, so they cluster. The five identical CSS
    // class-name literals anchor the bijective prop rename, so
    // [FUSED-CONTENT-GATE] routes the pair act-now `nearly_identical`.
    cloned_pair(
        "jsx-js-components",
        COMPONENT_MIN_NODES,
        ["OfferTile.js", "ProductCard.jsx"],
    ),
    // `<b>&amp;</b>` and `<b>plus</b>` differ only in that one slot is an
    // `html_character_reference` and the other is `jsx_text`. Both collapse
    // to the literal placeholder, so the two renamed components reach an
    // identical structure and cluster — the entity does not leak into the
    // fingerprint.
    cloned_pair(
        "jsx-entity-invariance",
        ENTITY_MIN_NODES,
        ["Ampersand.jsx", "Plus.jsx"],
    ),
];

// Implements [PIPELINE-NORMALIZE-AST] for JSX: every renamed component
// pair clusters as a byte-distinct, act-now `nearly_identical` clone.
#[test]
fn renamed_jsx_components_cluster_nearly_identical() -> Result<()> {
    assert_renamed_pairs(&COMPONENT_CLONES)
}

#[test]
fn two_unrelated_jsx_components_do_not_cluster() -> Result<()> {
    let _report = assert_no_clone_reported(
        "jsx-unrelated-components",
        UNRELATED_MIN_NODES,
        UNRELATED_FILES,
    )?;
    Ok(())
}

//! [FUSED-SHARED-SUBTREE-SAME-FILE] [FUSED-SHARED-SUBTREE-INDEX] Exact copies
//! grouped by family, so any two declarations can ask what they both hold.
//!
//! QUARANTINED. The builder that lived here deduplicated exact-pair endpoints
//! per file in `HashMap<(usize, usize), ([u8; 32], usize)>` keyed by byte range
//! alone, dropping `fingerprint.hash`. When a grammar wrapper and its child
//! share one exact byte range (for example Go's `expression_list` around a
//! `call_expression` on an assignment RHS), a later exact pair for the wrapper
//! overwrote the child's family entry. A drifted same-file pair whose shared
//! interior was that child then read `enclosed_nodes == 0` instead of `>= 30`
//! and vanished from the report as a false negative whenever an unrelated
//! function in the same file also wrapped the call.

use crate::fingerprint::Fingerprint;

/// Every endpoint of a proved exact pair, per file, ordered by range.
pub(super) struct CopyFamilies;

impl CopyFamilies {
    /// Opens the quarantined family index.
    pub(super) fn new<'a>(exact: impl Iterator<Item = (&'a Fingerprint, &'a Fingerprint)>) -> Self {
        drop(exact);
        Self
    }

    /// Quarantined: see the module documentation.
    pub(super) fn enclosed_nodes(&self, _left: &Fingerprint, _right: &Fingerprint) -> usize {
        let _ = self;
        #[allow(clippy::panic)]
        {
            panic!(
                "accuracy quarantine [FUSED-SHARED-SUBTREE-SAME-FILE]: CopyFamilies::new \
                 keyed exact-pair endpoints by (start, end) byte range alone, so a wrapper \
                 sharing one byte range with its child overwrote the child's Merkle family \
                 and silently dropped same-file near-miss clones; removed until a fresh \
                 implementation replaces it"
            )
        }
    }
}

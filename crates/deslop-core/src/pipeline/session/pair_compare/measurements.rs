//! Pair measurement structs and provider cosine validation ([FUSED-PAIR-SIGNALS]).

use super::text_identity::SourceIdentity;
use crate::{
    content::{ContentContradiction, ContentEvidence},
    embedding::{cosine_similarity, EmbeddingProvider},
    error::CoreError,
    pair::PairScore,
};

/// Pair axes and raw-content populations before admission gates.
#[derive(Clone, Copy)]
pub(super) struct Measurements {
    /// Three bounded shape/semantic axes.
    pub(super) score: PairScore,
    /// Keep the complete measured content, including rename proof and missing evidence.
    pub(super) content: ContentEvidence,
    /// [FUSED-SHARED-SUBTREE-CORE] Whether the aligned core is a copy,
    /// including the bounded Async-suffix call-edit case.
    pub(super) core: CoreCopy,
    /// Scope and container checks measured by the original rescue implementation.
    pub(super) rescue_scope: bool,
    /// Exact Merkle identity.
    pub(super) merkle_equal: bool,
    /// How far the two raw source ranges are the same text.
    pub(super) text: SourceIdentity,
    /// [FUSED-CONTENT-GATE-LITERAL-BOUND] One literal carries an endpoint
    /// and the two texts differ.
    pub(super) literal_bound: bool,
}

/// A copied core may additionally prove a bounded async call-selector edit.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CoreCopy {
    /// No copied aligned core was measured.
    Absent,
    /// The core is a copy without an async selector edit.
    Copied,
    /// The copied core contains a measured async selector edit.
    AsyncEdited,
}

impl CoreCopy {
    /// Builds only valid states from the shared core verdict.
    pub(super) fn from(copy: bool, contradiction: ContentContradiction) -> Self {
        match (copy, contradiction) {
            (false, _) => Self::Absent,
            (true, ContentContradiction::CallTargetAsyncEdit) => Self::AsyncEdited,
            (true, _) => Self::Copied,
        }
    }

    /// Whether the aligned core passed the shared content rule.
    pub(super) fn is_copy(self) -> bool {
        self != Self::Absent
    }

    /// Whether that passing core also proved the bounded async edit.
    pub(super) fn has_async_edit(self) -> bool {
        self == Self::AsyncEdited
    }
}

/// Validates two provider vectors and measures their canonical cosine.
pub(super) fn valid_cosine(
    provider: &dyn EmbeddingProvider,
    vectors: &[Vec<f32>],
) -> Result<f64, CoreError> {
    let dimensions = provider.spec().dimensions;
    let [left, right] = vectors else {
        return Err(CoreError::Embedding {
            message: "pair comparison provider returned invalid vectors".to_owned(),
        });
    };
    let valid = [left, right].into_iter().all(|vector| {
        vector.len() == dimensions && vector.iter().all(|component| component.is_finite())
    });
    if valid {
        return Ok(cosine_similarity(left, right));
    }
    Err(CoreError::Embedding {
        message: "pair comparison provider returned invalid vectors".to_owned(),
    })
}

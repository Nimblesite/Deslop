//! Rendering of [`crate::Report`] into derived formats.
//!
//! JSON is canonical — these modules take an already-materialised
//! [`crate::Report`] and produce human- or agent-friendly views over it
//! ([OUTPUT-SCHEMA-JSON]). `--from-report` re-uses these renderers
//! directly so formatting a cached report never re-parses a codebase.

pub mod ast;
pub mod highlight;
pub mod html;
mod html_buckets;
mod html_css;
mod html_escape;
mod html_footer;
mod html_snippets;
pub mod markdown;
pub mod text;

pub use ast::render_ast_dump;
pub use html::render_html;
pub use markdown::render_cluster_markdown;
pub use text::render_text;

/// [CLONE-BUCKETS-STRUCTURAL-ONLY] Shared wording for informational findings.
pub const INFORMATIONAL_FINDING_NOTE: &str = "Informational — not a clone.";

/// [LANG-CAND-CPP-MISREAD] Shared warning about files the grammar misread.
pub const MISREAD_FILES_NOTE: &str =
    "Deslop could not fully read these C++ files, usually because \
     of macros. Duplicates in them may be missing or wrong.";

/// [EXCLUSION-CONFIG] Shared wording for an occurrence `report_hide`
/// matched: listed, but not counted in its cluster's `occurrence_count`.
pub const HIDDEN_OCCURRENCE_NOTE: &str = "hidden by your config";

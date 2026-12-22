//! Top-level pipeline orchestration.
//!
//! Glues [PIPELINE-DISCOVER-FILES], [PIPELINE-NORMALIZE-AST],
//! [PIPELINE-FINGERPRINT-MERKLE], [PIPELINE-CLUSTER-EXACT], and
//! [PIPELINE-RANK-WORST-FIRST] together behind a single batch entry
//! point ([`PipelineSession`]). Exclusion policy ([EXCLUSION-CONFIG]) is applied
//! here: `exclude` filters discovery, `report_hide` flows into the
//! renderer so hidden-only clusters are omitted. Embedding policy
//! ([FUSED-EMBED-PROVIDER]) is applied here too: `EmbeddingSettings`
//! picks a provider/mode and the pass folds `embedding_cos` into
//! candidate pairs before fusion.

mod config;
mod corpus;
mod debug_ast;
mod embedding_batch;
mod embedding_observability;
mod embedding_pass;
mod open_buffers;
mod session;
mod signatures;

pub use config::{EmbeddingSettings, PipelineConfig};
pub(crate) use corpus::read_source;
pub use corpus::{
    build_extension_map, default_parsers, language_for_path, language_ids,
    watched_source_extensions,
};
pub use debug_ast::debug_ast_dump;
pub(crate) use open_buffers::canonical_key as canonical_source_path;
pub use open_buffers::{BufferEdit, OpenBuffers, SourceBytes};
pub use session::{PipelineSession, SnippetPart};

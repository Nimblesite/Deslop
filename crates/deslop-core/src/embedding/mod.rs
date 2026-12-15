//! Embedding pass ([TECH-EMBED-NEURAL] / [FUSED-EMBED-PROVIDER]).
//!
//! Pluggable `EmbeddingProvider` trait, a disk cache keyed by
//! `(content_hash, provider_id, model_id, model_version)`, and an HNSW
//! top-k pair generator that produces the `embedding_cos` signal
//! consumed by [FUSED-STRATEGY-BOUNDED-MAX].
//!
//! The module is deliberately small: the trait is the extension point
//! per [PIPELINE-LANG-TRAIT]-style "single surface" design, and every
//! other file in this module is a concrete collaborator implementing
//! that surface (provider implementation, on-disk cache, ANN index).
//!
//! The deterministic BLAKE3 test provider lives under [`test_support`],
//! gated behind the `test-support` Cargo feature so it never ships in the production
//! VSIX, LSP, or MCP binaries.

pub mod cache;
pub mod mode;
pub mod noop;
pub mod ollama;
pub mod pairs;
pub mod provider;
pub mod registry;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use cache::{bytes_hash, content_hash, EmbeddingCache};
pub use mode::{EmbeddingMode, ParseModeError};
pub use noop::{NoopProvider, NOOP_PROVIDER_ID};
pub use ollama::{
    list_models as list_ollama_models, OllamaModelInfo, OllamaProvider, DEFAULT_OLLAMA_ENDPOINT,
    DEFAULT_OLLAMA_MODEL,
};
pub use pairs::{cosine_similarity, embedding_pairs, EmbeddingPair};
pub use provider::{
    EmbeddingProvider, EmbeddingSpec, ProviderError, DEFAULT_MAX_INPUT_CHARS, DEFAULT_PROVIDER_ID,
};
pub use registry::{ProviderRegistry, RegistryError};

//! Formally verified, pure-Rust exact indexing and union-find kernels shared
//! by `deslop-core`.
//!
//! Keeping these production algorithms in a zero-dependency crate allows
//! `cargo kani -p deslop-index` to model-check the exact production functions
//! directly without compiling C tree-sitter grammars or async runtimes.

pub mod copy_families;
pub mod disjoint_sets;
mod fnv;
mod inline_vec;
pub mod posting_bucket;
pub mod shard_order;

pub use disjoint_sets::DisjointSets;
pub use posting_bucket::PostingBucket;

//! Formally verified, pure-Rust exact indexing and union-find kernels shared
//! by `deslop-core`.
//!
//! Keeping these production algorithms in a zero-dependency crate allows
//! `cargo kani -p deslop-index` to model-check the exact production functions
//! directly without compiling C tree-sitter grammars or async runtimes.

pub mod copy_families;
pub mod disjoint_sets;
mod fnv;
pub mod gate_math;
mod inline_vec;
pub mod live_invariants;
pub mod posting_bucket;
pub mod recovery_index;
pub mod shard_order;
pub mod signature_segment;
pub mod slot_codes;

pub use disjoint_sets::DisjointSets;
pub use posting_bucket::PostingBucket;
pub use signature_segment::{SegmentBuilder, SignatureSegment, SlotRow};
pub use slot_codes::{Recoding, SlotCodes};

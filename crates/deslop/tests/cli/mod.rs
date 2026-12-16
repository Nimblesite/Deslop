//! End-to-end CLI tests. Per CLAUDE.md, these are the only kind of
//! test the project ships: they drive the binary as a black box against
//! fixture input and assert on rendered outputs and exit codes.

pub(crate) mod support;

pub(crate) mod bucket_groups;
mod cache_and_debug;
mod category_members;
mod config;
mod debug_ast;
mod detection;
mod embedding_ollama;
mod embedding_stub;
mod from_report;
mod invocation;
mod jobs;
mod language_sections;
mod logging;
pub(crate) mod metrics;
mod pair_compare;
mod report_css;
mod routing;
mod summary;
mod table_scaling;
mod thresholds;
pub(crate) mod total_include;

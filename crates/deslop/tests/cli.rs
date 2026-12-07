//! End-to-end CLI tests. Per CLAUDE.md, these are the only kind of
//! test the project ships: they drive the binary as a black box against
//! fixture input and assert on rendered outputs and exit codes.

#[path = "cli/support.rs"]
pub(crate) mod support;

#[path = "cli/bucket_groups.rs"]
pub(crate) mod bucket_groups;
#[path = "cli/cache_and_debug.rs"]
mod cache_and_debug;
#[path = "cli/category_members.rs"]
mod category_members;
#[path = "cli/config.rs"]
mod config;
#[path = "cli/debug_ast.rs"]
mod debug_ast;
#[path = "cli/detection.rs"]
mod detection;
#[path = "cli/embedding_ollama.rs"]
mod embedding_ollama;
#[path = "cli/embedding_stub.rs"]
mod embedding_stub;
#[path = "cli/from_report.rs"]
mod from_report;
#[path = "cli/invocation.rs"]
mod invocation;
#[path = "cli/jobs.rs"]
mod jobs;
#[path = "cli/language_sections.rs"]
mod language_sections;
#[path = "cli/logging.rs"]
mod logging;
#[path = "cli/metrics.rs"]
pub(crate) mod metrics;
#[path = "cli/pair_compare.rs"]
mod pair_compare;
#[path = "cli/report_css.rs"]
mod report_css;
#[path = "cli/routing.rs"]
mod routing;
#[path = "cli/summary.rs"]
mod summary;
#[path = "cli/table_scaling.rs"]
mod table_scaling;
#[path = "cli/thresholds.rs"]
mod thresholds;
#[path = "cli/total_include.rs"]
pub(crate) mod total_include;

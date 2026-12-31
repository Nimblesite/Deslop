//! [LANG-CAND-BASH] Real LSP/MCP binaries publish native shell findings: a
//! deploy script copied into a backup script reaches an agent as `bash`.

#![cfg(unix)]

use crate::common::language_label::assert_language_label_over_mcp;
use anyhow::Result;

const FIXTURE: &str = "bash-mcp";
const EXTENSION: &str = "sh";
const LANGUAGE: &str = "bash";
const CONTRACT: &str = "[LANG-CAND-BASH]";

#[test]
fn bash_clusters_keep_their_language_over_mcp() -> Result<()> {
    assert_language_label_over_mcp(FIXTURE, EXTENSION, LANGUAGE, CONTRACT)
}

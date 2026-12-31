//! [LANG-CAND-JAVA] Real LSP/MCP binaries publish native Java findings: a
//! sorted linked-list insert renamed and retyped reaches an agent as `java`.

#![cfg(unix)]

use crate::common::language_label::assert_language_label_over_mcp;
use anyhow::Result;

const FIXTURE: &str = "java-mcp";
const EXTENSION: &str = "java";
const LANGUAGE: &str = "java";
const CONTRACT: &str = "[LANG-CAND-JAVA]";

#[test]
fn java_clusters_keep_their_language_over_mcp() -> Result<()> {
    assert_language_label_over_mcp(FIXTURE, EXTENSION, LANGUAGE, CONTRACT)
}

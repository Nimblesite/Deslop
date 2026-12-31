//! [LANG-CAND-C] Real LSP/MCP binaries publish native C findings: a sorted
//! insert renamed and retyped into a priority queue reaches an agent as `c`.
//! [LANG-CAND-CPP] The same family's C++ grammar reaches an agent as `cpp`.

#![cfg(unix)]

use crate::common::language_label::assert_language_label_over_mcp;
use anyhow::Result;

const FIXTURE: &str = "c-mcp";
const EXTENSION: &str = "c";
const LANGUAGE: &str = "c";
const CONTRACT: &str = "[LANG-CAND-C]";
const CPP_FIXTURE: &str = "cpp-mcp";
const CPP_EXTENSION: &str = "cpp";
const CPP_LANGUAGE: &str = "cpp";
const CPP_CONTRACT: &str = "[LANG-CAND-CPP]";

#[test]
fn c_clusters_keep_their_language_over_mcp() -> Result<()> {
    assert_language_label_over_mcp(FIXTURE, EXTENSION, LANGUAGE, CONTRACT)
}

#[test]
fn cpp_clusters_keep_their_language_over_mcp() -> Result<()> {
    assert_language_label_over_mcp(CPP_FIXTURE, CPP_EXTENSION, CPP_LANGUAGE, CPP_CONTRACT)
}

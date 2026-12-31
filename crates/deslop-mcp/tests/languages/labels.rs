//! Real LSP/MCP binaries publish each language's findings under its own
//! id: one row per fixture, so the next language is one more row
//! ([LANG-CAND-C], [LANG-CAND-CPP], [LANG-CAND-BASH], [LANG-CAND-JAVA],
//! [LANG-CAND-OSPREY]).

#![cfg(unix)]

use crate::common::language_label::assert_language_label_over_mcp;
use anyhow::Result;

const OSPREY_CONTRACT: &str = "[LANG-CAND-OSPREY]";
const OSPREY_PYTHON: &str = "osprey-python";
const PYTHON_EXTENSION: &str = "py";

/// One test per `name: (fixture, extension, language id, contract)` row.
macro_rules! labels_over_mcp {
    ($($name:ident: ($fixture:expr, $extension:expr, $language:expr, $contract:expr);)+) => {
        $(
            #[test]
            fn $name() -> Result<()> {
                assert_language_label_over_mcp($fixture, $extension, $language, $contract)
            }
        )+
    };
}

labels_over_mcp! {
    // A sorted insert renamed and retyped into a priority queue.
    c_clusters_keep_their_language_over_mcp: ("c-mcp", "c", "c", "[LANG-CAND-C]");
    cpp_clusters_keep_their_language_over_mcp: ("cpp-mcp", "cpp", "cpp", "[LANG-CAND-CPP]");
    // A deploy script copied into a backup script.
    bash_clusters_keep_their_language_over_mcp: ("bash-mcp", "sh", "bash", "[LANG-CAND-BASH]");
    java_clusters_keep_their_language_over_mcp: ("java-mcp", "java", "java", "[LANG-CAND-JAVA]");
    osprey_clusters_keep_their_language_over_mcp:
        ("osprey-identical", "osp", "osprey", OSPREY_CONTRACT);
    osprey_ml_clusters_keep_their_language_over_mcp:
        ("osprey-ml", "ospml", "osprey-ml", OSPREY_CONTRACT);
    osprey_python_marker_keeps_its_language_over_mcp:
        ("osprey-python-marker", PYTHON_EXTENSION, OSPREY_PYTHON, OSPREY_CONTRACT);
    osprey_python_project_keeps_its_language_over_mcp:
        ("osprey-python-project", PYTHON_EXTENSION, OSPREY_PYTHON, OSPREY_CONTRACT);
}

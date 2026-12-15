//! [MCP-TOOL-DUPLICATES] `clusters_hidden` counts only hidden clusters matching
//! the active query filters and scope (gh #645).

use std::fs;

use anyhow::Result;
use common::{
    mcp_calls::{call_tool, structured_tool_result},
    mcp_child::McpChild,
    mcp_wire::{
        CLUSTERS_POINTER, CSHARP_LANGUAGE, DETAIL_FIELD, DETAIL_SUMMARY, DUPLICATES_TOOL,
        LIMIT_PARAM, MIN_SIZE_FIELD, OFFSET_PARAM, PATH_FIELD, QUERY_PAGE_LIMIT, RESCAN_TOOL,
        TOTAL_CLUSTERS_POINTER,
    },
    value_array, value_get,
};
use serde_json::{json, Value};
use tempfile::TempDir;

use crate::common;

const CLUSTERS_HIDDEN_POINTER: &str = "/clusters_hidden";
const CLIENT_NAME: &str = "duplicates-hidden-test";
const PYTHON_LANGUAGE: &str = "python";
const OUTSIDE_DIR: &str = "aaa_outside";
const TARGET_DIR: &str = "zzz_target";
const NO_MATCH_PATH: &str = "ZZZ_NO_MATCH";
const EXCLUSIVE_MIN_SIZE: u64 = 99_999;
const TOTAL_HIDDEN_CLUSTERS: u64 = 3;
const TARGET_HIDDEN_CLUSTERS: u64 = 1;
const OUTSIDE_HIDDEN_CLUSTERS: u64 = 2;
const CSHARP_HIDDEN_CLUSTERS: u64 = 2;
const PYTHON_HIDDEN_CLUSTERS: u64 = 1;
const ZERO_CLUSTERS: u64 = 0;

const VISIBLE_ALPHA: &str = r"namespace Demo {
    public class AlphaService {
        public int Compute(int seed, int factor) {
            var total = seed + factor;
            for (var i = 0; i < factor; i++) {
                total = total * 2 + i - seed;
            }
            return total;
        }
    }
}
";

const VISIBLE_BETA: &str = r"namespace Demo {
    public class BetaService {
        public int Evaluate(int baseVal, int weight) {
            var acc = baseVal + weight;
            for (var idx = 0; idx < weight; idx++) {
                acc = acc * 2 + idx - baseVal;
            }
            return acc;
        }
    }
}
";

const HIDDEN_CSHARP_OUTSIDE: &str = r#"namespace GeneratedOutside {
    public class OutsideCodec {
        public string FormatTag(string prefix, int count, bool upper) {
            var buffer = prefix + ":";
            while (count > 0) {
                buffer = buffer + count.ToString();
                count = count - 1;
            }
            return upper ? buffer.ToUpperInvariant() : buffer.ToLowerInvariant();
        }
    }
}
"#;

const HIDDEN_CSHARP_TARGET: &str = r"namespace GeneratedTarget {
    public class TargetRouter {
        public long RouteHash(long start, long limit, long salt) {
            var current = start ^ salt;
            if (limit > 10) {
                current = (current << 3) + limit - salt;
            } else {
                current = (current >> 1) + start * 5;
            }
            return current ^ (limit + 17);
        }
    }
}
";

const HIDDEN_PYTHON_OUTSIDE: &str = r"def decode_packet(header, payload, scale, limit):
    checksum = header * scale + 7
    bonus = payload * 2 - limit
    for offset in range(scale):
        if offset % 2 == 0:
            checksum = checksum + payload + offset
            bonus = bonus + header - offset
        else:
            checksum = checksum - offset * 3
            bonus = bonus * 2 + limit
    if checksum > limit:
        return (checksum ^ header) + bonus
    return (bonus ^ payload) - checksum
";

fn seed_hidden_workspace() -> Result<TempDir> {
    let dir = TempDir::new()?;
    let outside = dir.path().join(OUTSIDE_DIR);
    let target = dir.path().join(TARGET_DIR);
    fs::create_dir_all(&outside)?;
    fs::create_dir_all(&target)?;
    fs::write(outside.join("Alpha.cs"), VISIBLE_ALPHA)?;
    fs::write(target.join("Beta.cs"), VISIBLE_BETA)?;
    fs::write(outside.join("OutsideOne.g.cs"), HIDDEN_CSHARP_OUTSIDE)?;
    fs::write(outside.join("OutsideTwo.g.cs"), HIDDEN_CSHARP_OUTSIDE)?;
    fs::write(target.join("TargetOne.g.cs"), HIDDEN_CSHARP_TARGET)?;
    fs::write(target.join("TargetTwo.g.cs"), HIDDEN_CSHARP_TARGET)?;
    fs::write(
        outside.join("proto_one.generated.py"),
        HIDDEN_PYTHON_OUTSIDE,
    )?;
    fs::write(
        outside.join("proto_two.generated.py"),
        HIDDEN_PYTHON_OUTSIDE,
    )?;
    Ok(dir)
}

fn assert_hidden_for(child: &mut McpChild, args: &Value, expected: u64) -> Result<Value> {
    let page = structured_tool_result(&call_tool(child, DUPLICATES_TOOL, args)?)?;
    let actual = value_get(&page, CLUSTERS_HIDDEN_POINTER)?
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("missing integer clusters_hidden: {page}"))?;
    assert_eq!(
        actual, expected,
        "unexpected clusters_hidden for {args}: {page}"
    );
    Ok(page)
}

fn assert_path_and_language_filters(child: &mut McpChild) -> Result<()> {
    let target = assert_hidden_for(
        child,
        &json!({
            (OFFSET_PARAM): 0,
            (LIMIT_PARAM): QUERY_PAGE_LIMIT,
            (DETAIL_FIELD): DETAIL_SUMMARY,
            "path_contains": TARGET_DIR,
        }),
        TARGET_HIDDEN_CLUSTERS,
    )?;
    let target_rows = value_array(&target, CLUSTERS_POINTER)?;
    let first = target_rows
        .first()
        .ok_or_else(|| anyhow::anyhow!("expected target cluster: {target}"))?;
    assert!(first
        .pointer("/first_occurrence/path")
        .and_then(Value::as_str)
        .is_some_and(|path| path.contains(TARGET_DIR)));

    let _outside = assert_hidden_for(
        child,
        &json!({ "path_contains": OUTSIDE_DIR, (DETAIL_FIELD): DETAIL_SUMMARY }),
        OUTSIDE_HIDDEN_CLUSTERS,
    )?;
    let empty = assert_hidden_for(
        child,
        &json!({ "path_contains": NO_MATCH_PATH, (DETAIL_FIELD): DETAIL_SUMMARY }),
        ZERO_CLUSTERS,
    )?;
    assert_eq!(
        value_get(&empty, TOTAL_CLUSTERS_POINTER)?.as_u64(),
        Some(ZERO_CLUSTERS)
    );
    let _py = assert_hidden_for(
        child,
        &json!({ "languages": [PYTHON_LANGUAGE], (DETAIL_FIELD): DETAIL_SUMMARY }),
        PYTHON_HIDDEN_CLUSTERS,
    )?;
    let _cs = assert_hidden_for(
        child,
        &json!({ "languages": [CSHARP_LANGUAGE], (DETAIL_FIELD): DETAIL_SUMMARY }),
        CSHARP_HIDDEN_CLUSTERS,
    )?;
    let _py_in_target = assert_hidden_for(
        child,
        &json!({
            "languages": [PYTHON_LANGUAGE],
            "path_contains": TARGET_DIR,
            (DETAIL_FIELD): DETAIL_SUMMARY,
        }),
        ZERO_CLUSTERS,
    )?;
    Ok(())
}

fn assert_size_kind_scope_and_rescan(child: &mut McpChild) -> Result<()> {
    let _min = assert_hidden_for(
        child,
        &json!({ (MIN_SIZE_FIELD): EXCLUSIVE_MIN_SIZE, (DETAIL_FIELD): DETAIL_SUMMARY }),
        ZERO_CLUSTERS,
    )?;
    let _nearly = assert_hidden_for(
        child,
        &json!({ "kinds": ["nearly_identical"], (DETAIL_FIELD): DETAIL_SUMMARY }),
        ZERO_CLUSTERS,
    )?;
    let _ident = assert_hidden_for(
        child,
        &json!({ "kinds": ["identical"], (DETAIL_FIELD): DETAIL_SUMMARY }),
        TOTAL_HIDDEN_CLUSTERS,
    )?;
    let hidden_file = assert_hidden_for(
        child,
        &json!({ (PATH_FIELD): format!("{TARGET_DIR}/TargetOne.g.cs"), (DETAIL_FIELD): DETAIL_SUMMARY }),
        TARGET_HIDDEN_CLUSTERS,
    )?;
    assert_eq!(
        value_get(&hidden_file, TOTAL_CLUSTERS_POINTER)?.as_u64(),
        Some(ZERO_CLUSTERS)
    );
    let _visible_file = assert_hidden_for(
        child,
        &json!({ (PATH_FIELD): format!("{TARGET_DIR}/Beta.cs"), (DETAIL_FIELD): DETAIL_SUMMARY }),
        ZERO_CLUSTERS,
    )?;
    let rescan = structured_tool_result(&call_tool(
        child,
        RESCAN_TOOL,
        &json!({ "path_contains": TARGET_DIR, (DETAIL_FIELD): DETAIL_SUMMARY }),
    )?)?;
    assert_eq!(
        value_get(&rescan, "/page/clusters_hidden")?.as_u64(),
        Some(TARGET_HIDDEN_CLUSTERS)
    );
    Ok(())
}

#[test]
fn duplicates_clusters_hidden_matches_active_filters_and_scope() -> Result<()> {
    let workspace = seed_hidden_workspace()?;
    let mut child = McpChild::spawn(workspace.path(), &[])?;
    let _init = child.initialize(CLIENT_NAME)?;
    let unfiltered = assert_hidden_for(
        &mut child,
        &json!({ (OFFSET_PARAM): 0, (LIMIT_PARAM): QUERY_PAGE_LIMIT, (DETAIL_FIELD): DETAIL_SUMMARY }),
        TOTAL_HIDDEN_CLUSTERS,
    )?;
    assert!(
        value_get(&unfiltered, TOTAL_CLUSTERS_POINTER)?
            .as_u64()
            .unwrap_or(0)
            >= 1
    );
    assert_path_and_language_filters(&mut child)?;
    assert_size_kind_scope_and_rescan(&mut child)?;
    let _ = child.finish();
    Ok(())
}

//! [MCP-IPC-WIRE-MISMATCH] Every IPC reply envelope says which build wrote
//! it and where that build's `deslop-mcp` is, results and errors alike, so a
//! client from another build is refused by name and told what to register.

use std::path::Path;

use serde_json::{json, Value};

use super::{json_rpc_response, BUNDLED_MCP_FIELD, BUNDLED_MCP_NAME, PRODUCER_FIELD};

/// A correlation id for the envelopes under test.
const ID: u64 = 7;

/// Both envelope shapes a handler can produce.
fn envelopes() -> [Value; 2] {
    [
        json_rpc_response(&json!(ID), Ok(json!({ "clusters": [] }))),
        json_rpc_response(
            &json!(ID),
            Err(json!({ "code": -32_602, "message": "bad params" })),
        ),
    ]
}

#[test]
fn every_reply_envelope_stamps_this_build_and_its_bundled_mcp() -> anyhow::Result<()> {
    let beside = std::env::current_exe()?
        .parent()
        .map(|dir| dir.join(BUNDLED_MCP_NAME))
        .ok_or_else(|| anyhow::anyhow!("the test binary has a directory"))?;
    for envelope in envelopes() {
        assert_eq!(
            envelope.get(PRODUCER_FIELD).and_then(Value::as_str),
            Some(deslop_core::version()),
            "the envelope names the build that wrote it: {envelope}"
        );
        let bundled = envelope
            .get(BUNDLED_MCP_FIELD)
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("the envelope names its deslop-mcp: {envelope}"))?;
        assert_eq!(
            Path::new(bundled),
            beside,
            "it is the deslop-mcp beside this binary"
        );
        assert_eq!(envelope.get("id"), Some(&json!(ID)), "the id is echoed");
    }
    let [result, error] = envelopes();
    assert!(
        result.get("result").is_some() && result.get("error").is_none(),
        "{result}"
    );
    assert!(
        error.get("error").is_some() && error.get("result").is_none(),
        "{error}"
    );
    Ok(())
}

/// Builds a cold-start `LiveService` without a measured first report yet.
fn cold_service(root: &Path) -> std::sync::Arc<deslop_core::live::LiveService> {
    let provider = std::sync::Arc::new(deslop_core::embedding::NoopProvider::new());
    let (session, _) = deslop_core::live::AnalysisSession::open_for_refresh(
        root.to_path_buf(),
        30,
        false,
        None,
        provider,
        deslop_core::embedding::EmbeddingMode::Off,
    );
    std::sync::Arc::new(deslop_core::live::LiveService::with_first_report(
        std::sync::Arc::new(tokio::sync::Mutex::new(session)),
        false,
    ))
}

#[test]
fn ipc_allows_list_models_during_cold_start_and_recovers_failed_scan_via_refresh(
) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let workspace = tempfile::tempdir()?;
    let service = cold_service(workspace.path());
    let (tx, mut rx) = tokio::sync::broadcast::channel(8);

    let pending =
        super::dispatch::dispatch("report/get", &json!({}), &service, &tx, runtime.handle());
    let code = pending
        .err()
        .and_then(|e| e.get("code").and_then(Value::as_i64));
    assert_eq!(
        code,
        Some(deslop_core::wire_generated::ErrorCode::AnalysisInProgress as i64)
    );

    let models = super::dispatch::dispatch(
        "embedding/listModels",
        &json!({}),
        &service,
        &tx,
        runtime.handle(),
    );
    assert!(
        models.is_ok(),
        "embedding/listModels must work during cold start: {models:?}"
    );

    service.finish_first_report(Err("broken .deslop.toml".to_owned()));
    let refreshed = super::dispatch::dispatch(
        crate::commands::REFRESH_REPORT,
        &json!({}),
        &service,
        &tx,
        runtime.handle(),
    );
    assert!(
        refreshed.is_ok(),
        "IPC refreshReport must recover failed scan: {refreshed:?}"
    );
    assert_eq!(service.first_report_status(), Some(Ok(())));
    assert!(
        rx.try_recv().is_ok(),
        "recovery refresh must broadcast report/changed"
    );
    let report =
        super::dispatch::dispatch("report/get", &json!({}), &service, &tx, runtime.handle());
    assert!(
        report.is_ok(),
        "report/get must succeed after IPC recovery: {report:?}"
    );
    Ok(())
}

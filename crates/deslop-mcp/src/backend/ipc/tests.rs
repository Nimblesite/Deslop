//! Unit pins for the JSON-RPC envelope decode ([MCP-IPC-TRANSPORT]): the
//! result comes back whole, an error envelope is never read as a result,
//! and a pass still in flight is named as such.

use std::path::PathBuf;

use deslop_core::wire_generated::ErrorCode;
use serde_json::{json, Value};

use super::decode_response;
use crate::backend::BackendError;

/// A method whose reply carries no version stamp to check.
const METHOD: &str = "report/forRange";
/// The endpoint a refusal would name.
const ENDPOINT: &str = "/workspace/.deslop/cache/deslop.sock";
/// What the server says while its first pass is still running.
const PENDING_MESSAGE: &str = "analysis in progress: 12 of 40 files";

/// Decodes one reply line whose envelope `body` this build stamped.
fn decode(body: Value) -> Result<Value, BackendError> {
    let mut envelope = json!({"jsonrpc": "2.0", "id": 1, "tool_version": crate::version()});
    if let (Some(envelope), Value::Object(body)) = (envelope.as_object_mut(), body) {
        envelope.extend(body);
    }
    decode_response(&format!("{envelope}\n"), METHOD, &PathBuf::from(ENDPOINT))
}

#[test]
fn a_result_is_returned_whole_and_an_error_is_never_a_result() -> Result<(), String> {
    let result = json!([{"id": "alpha", "mass": 40, "occurrences": [{"start": 0, "end": 9}]}]);
    let decoded = decode(json!({"result": result.clone()})).map_err(|error| error.to_string())?;
    assert_eq!(
        decoded, result,
        "every field of the result survives the decode"
    );

    let null = decode(json!({"result": null})).map_err(|error| error.to_string())?;
    assert_eq!(null, Value::Null, "a null result is still a result");

    let pending = decode(json!({
        "error": {"code": ErrorCode::AnalysisInProgress as i32, "message": PENDING_MESSAGE},
    }));
    assert!(
        matches!(&pending, Err(BackendError::AnalysisInProgress(message)) if message == PENDING_MESSAGE),
        "a pass in flight is named, not reported as a transport fault: {pending:?}"
    );

    let failed = decode(json!({"error": {"code": -32000, "message": "boom"}}));
    assert!(
        matches!(&failed, Err(BackendError::IpcTransport(message)) if message.contains("boom")),
        "any other error keeps its message: {failed:?}"
    );

    let empty = decode(json!({}));
    assert!(
        matches!(&empty, Err(BackendError::IpcTransport(message)) if message.contains("missing result")),
        "an envelope with neither result nor error is refused: {empty:?}"
    );

    let garbage = decode_response("not json\n", METHOD, &PathBuf::from(ENDPOINT));
    assert!(
        matches!(&garbage, Err(BackendError::IpcTransport(message)) if message.contains("not valid JSON")),
        "a reply that is not JSON is refused: {garbage:?}"
    );
    Ok(())
}

use super::*;
use serde_json::json;

#[test]
fn response_and_error_info_roundtrip() {
  rt::<DaemonOutbound>(
    r#"{"type":"response","id":"r1","command":"prompt","success":true,"data":{"x":1}}"#,
  );
  rt::<DaemonOutbound>(
    r#"{"type":"response","id":"r2","command":"attach","success":false,"error":"boom","errorInfo":{"code":"session_already_active","sessionPath":"/s.jsonl","activeSessionId":"a"}}"#,
  );
  rt::<DaemonOutbound>(
    r#"{"type":"response","command":"import_jsonl","success":false,"error":"e","errorInfo":{"code":"session_import_file_not_found","filePath":"/x"}}"#,
  );
}

#[test]
fn snapshot_purpose_tags_match_the_wire() {
  assert_eq!(
    serde_json::to_value(SnapshotPurpose::Attach).unwrap(),
    json!("attach")
  );
  assert_eq!(
    serde_json::to_value(SnapshotPurpose::Replacement).unwrap(),
    json!("replacement")
  );
  // The catch-up purpose is `resync` on the wire, never `catchup`.
  assert_eq!(
    serde_json::to_value(SnapshotPurpose::Catchup).unwrap(),
    json!("resync")
  );
  assert_eq!(
    serde_json::from_value::<SnapshotPurpose>(json!("resync")).unwrap(),
    SnapshotPurpose::Catchup
  );
}

#[test]
fn hello_and_snapshot_roundtrip() {
  rt::<DaemonOutbound>(
    r#"{"type":"daemon_hello","socketPath":"/sock","protocol":{"name":"eukhe.daemon","version":7},"schemaId":"protocol-7-schema-28-92bc5368a082","schemaRevision":28,"appVersion":"1.0","supervisorGeneration":"g","supervisorPid":42,"clientId":"c","serverCapabilities":["attach_snapshot","event_sequence"]}"#,
  );
  let msg = r#"{"role":"user","content":"hi","timestamp":1}"#;
  rt::<DaemonOutbound>(&format!(
    r#"{{"type":"session_attached","activeSessionId":"s","state":{{"a":1}},"messages":[{msg}],"replay":{{"status":"complete","toSequence":5}},"lastEventSequence":5}}"#
  ));
  rt::<DaemonOutbound>(
    r#"{"type":"session_snapshot_chunk","activeSessionId":"s","snapshotId":"sn","index":0,"messages":[{"role":"assistant","content":[{"type":"text","text":"t"}],"api":"a","provider":"p","model":"m","usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},"stopReason":"stop","timestamp":1}]}"#,
  );
}

/// A typed refusal this build does not know degrades to
/// [`DaemonErrorInfo::Unknown`] instead of failing the response's
/// deserialization: a newer daemon's unknown `code` must leave the
/// plain refusal message (which rides the same response) to classify
/// the rejection, never drop the response to the request timeout.
#[test]
fn an_unknown_error_info_code_degrades_to_unknown() {
  let parsed: DaemonErrorInfo =
    serde_json::from_str(r#"{"code":"some_future_code"}"#).expect("parse");
  assert_eq!(parsed, DaemonErrorInfo::Unknown);
  // The known codes keep their typed shape.
  let typed: DaemonErrorInfo =
    serde_json::from_str(r#"{"code":"worker_overloaded"}"#).expect("parse");
  assert_eq!(typed, DaemonErrorInfo::WorkerOverloaded);
}

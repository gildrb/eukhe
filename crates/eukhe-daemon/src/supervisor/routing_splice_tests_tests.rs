use super::{response_line, spliced_client_line, DaemonResponse, SpliceEcho};
use serde_json::json;

/// A worker's attach payload, as its response writer serializes it.
fn worker_attach_payload() -> Vec<u8> {
  crate::protocol::response_line_bytes(&DaemonResponse {
    id: None,
    command: "attach".to_string(),
    success: true,
    data: Some(json!({
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "activeSessionId": "s1",
        "snapshot": {
            "messages": [{ "role": "user", "content": "\"command\":\"attach\" é", "timestamp": 1.5 }],
        },
        "lastEventSequence": 5,
    })),
    error: None,
    error_info: None,
  })
}

/// The typed path's line: parse, stamp the id and command, re-serialize.
fn typed_line(payload: &[u8], command_id: &str, command: &str) -> Vec<u8> {
  let mut response: DaemonResponse = serde_json::from_slice(payload).expect("a response");
  response.id = Some(command_id.to_string());
  response.command = command.to_string();
  let mut line = serde_json::to_vec(&response_line(&response)).expect("a line");
  line.push(b'\n');
  line
}

#[test]
fn a_spliced_line_is_the_typed_line() {
  let payload = worker_attach_payload();
  for (echo, command) in [
    (SpliceEcho::Worker, "attach"),
    (SpliceEcho::Reattach, "reattach"),
  ] {
    assert!(echo.splices(&payload));
    assert_eq!(
      spliced_client_line("r1", echo, payload.clone()),
      typed_line(&payload, "r1", command)
    );
  }
}

#[test]
fn only_a_response_line_splices() {
  let prompt = br#"{"type":"response","command":"prompt","success":true}"#;
  assert!(SpliceEcho::Worker.splices(prompt));
  assert!(!SpliceEcho::Reattach.splices(prompt));
  assert!(!SpliceEcho::Worker.splices(br#"{"id":"w1","type":"response"}"#));
}

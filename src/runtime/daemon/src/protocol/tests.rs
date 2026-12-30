use super::*;
use serde_json::json;

#[test]
fn kernel_bash_activity_commands_are_session_scoped() {
  for (command, kind) in [
    (
      serde_json::json!({"type":"list_kernel_bash","activeSessionId":"session"}),
      "list_kernel_bash",
    ),
    (
      serde_json::json!({"type":"tail_kernel_bash","activeSessionId":"session","activityId":"opaque","lines":20}),
      "tail_kernel_bash",
    ),
    (
      serde_json::json!({"type":"kill_kernel_bash","activeSessionId":"session","activityId":"opaque"}),
      "kill_kernel_bash",
    ),
  ] {
    let line = serde_json::json!({"type":"command","id":"c1", "protocol":current_protocol_info(), "command":command}).to_string();
    let parsed = parse_supervisor_command_line(&line).unwrap();
    assert_eq!(parsed.command.wire_name(), kind);
    assert_eq!(parsed.command.active_session_id(), Some("session"));
    assert!(eukhe_types::daemon::is_session_plane_daemon_command(kind));
  }
  assert!(default_server_capabilities().contains(&DaemonServerCapability::KernelBashActivity));
}

#[test]
fn answer_editor_permission_is_session_scoped() {
  let line = json!({
      "type": "command",
      "id": "c1",
      "protocol": current_protocol_info(),
      "command": {
          "type": "answer_editor_permission",
          "activeSessionId": "session",
          "requestId": "r1",
          "verdict": "allow",
      },
  })
  .to_string();
  let parsed = parse_supervisor_command_line(&line).unwrap();
  assert_eq!(
    (
      parsed.command.wire_name(),
      parsed.command.active_session_id(),
      KNOWN_COMMAND_TYPES.contains(&"answer_editor_permission"),
      eukhe_types::daemon::is_session_plane_daemon_command("answer_editor_permission"),
    ),
    ("answer_editor_permission", Some("session"), true, true)
  );
}

#[test]
fn factory_activity_commands_are_session_scoped() {
  for (command, action, run_id, spec_id, timeout_ms) in [
    (
      serde_json::json!({"type":"factory_activity","activeSessionId":"session","action":"graph"}),
      "graph",
      None::<&str>,
      None::<&str>,
      None::<u64>,
    ),
    (
      serde_json::json!({"type":"factory_activity","activeSessionId":"session","action":"watch","runId":"run-1","timeoutMs":2000}),
      "watch",
      Some("run-1"),
      None,
      Some(2000),
    ),
    (
      serde_json::json!({"type":"factory_activity","activeSessionId":"session","action":"run","specId":"review-loop"}),
      "run",
      None,
      Some("review-loop"),
      None,
    ),
    (
      serde_json::json!({"type":"factory_activity","activeSessionId":"session","action":"stop","runId":"run-1"}),
      "stop",
      Some("run-1"),
      None,
      None,
    ),
  ] {
    let line = serde_json::json!({"type":"command","id":"c1", "protocol":current_protocol_info(), "command":command}).to_string();
    let parsed = parse_supervisor_command_line(&line).unwrap();
    assert_eq!(parsed.command.wire_name(), "factory_activity");
    assert_eq!(parsed.command.active_session_id(), Some("session"));
    match &parsed.command {
      DaemonCommand::FactoryActivity {
        action: parsed_action,
        run_id: parsed_run,
        spec_id: parsed_spec,
        timeout_ms: parsed_timeout,
        ..
      } => {
        assert_eq!(parsed_action.as_str(), action);
        assert_eq!(parsed_run.as_deref(), run_id);
        assert_eq!(parsed_spec.as_deref(), spec_id);
        assert_eq!(*parsed_timeout, timeout_ms);
      }
      _ => panic!("expected FactoryActivity"),
    }
  }
  assert!(default_server_capabilities().contains(&DaemonServerCapability::FactoryActivity));
}

#[test]
fn envelope_round_trips() {
  let line = r#"{"type":"command","id":"c1","protocol":{"name":"eukhe.daemon","version":7},"command":{"type":"list","all":true}}"#;
  let envelope = parse_supervisor_command_line(line).expect("envelope parses");
  assert_eq!(envelope.id, "c1");
  assert!(matches!(envelope.command, DaemonCommand::List { .. }));
}

#[test]
fn supervisor_parser_preserves_envelope_and_bare_error_shapes() {
  let cases = [
    (
      r#"{"type":"list"}"#,
      "Daemon commands require protocol 7 or newer",
    ),
    (
      r#"{"type":"command","protocol":{"name":"eukhe.daemon","version":7},"command":{"type":"list"}}"#,
      "Invalid daemon command: command envelope is missing id",
    ),
    (
      r#"{"type":"command","id":"x","protocol":{"name":"eukhe.daemon","version":7},"clientId":42,"command":{"type":"list"}}"#,
      "Invalid daemon command: clientId must be a string",
    ),
    (
      r#"{"type":"command","id":"x","protocol":{"name":"eukhe.daemon","version":7}}"#,
      "Invalid daemon command: command envelope is missing command",
    ),
    (
      r#"{"type":"command","id":"x","protocol":{"name":"eukhe.daemon","version":7},"command":{"type":"not-real"}}"#,
      "Unknown daemon command: not-real",
    ),
    (
      r#"{"type":"command","id":"x","protocol":{"name":"eukhe.daemon","version":7},"command":{"type":"prompt"}}"#,
      "Invalid daemon command: malformed prompt command",
    ),
  ];
  for (line, expected) in cases {
    assert_eq!(
      parse_supervisor_command_line(line).unwrap_err().to_string(),
      expected
    );
  }
  let command = json!({"type":"prompt", "activeSessionId":"s", "message":"hello", "content":{"blocks":[{"text":"nested"}]}});
  let line = json!({"type":"command", "id":"x", "clientId":"client", "protocol":{"name":"eukhe.daemon","version":7}, "command":command}).to_string();
  let parsed = parse_supervisor_command_line(&line).unwrap();
  assert_eq!(parsed.id, "x");
  assert_eq!(parsed.client_id.as_deref(), Some("client"));
  assert_eq!(serde_json::to_value(parsed.command).unwrap(), command);
}

#[test]
fn unknown_command_is_preserved() {
  let line = r#"{"type":"command","id":"c2","protocol":{"name":"eukhe.daemon","version":7},"command":{"type":"bogus_command","activeSessionId":"x"}}"#;
  let err = parse_supervisor_command_line(line).unwrap_err();
  assert_eq!(err.to_string(), "Unknown daemon command: bogus_command");
}

#[test]
fn old_protocol_is_rejected() {
  let line = r#"{"type":"command","id":"c3","protocol":{"name":"eukhe.daemon","version":6},"command":{"type":"list"}}"#;
  let err = parse_supervisor_command_line(line).unwrap_err();
  assert_eq!(
    err.to_string(),
    "Daemon commands require protocol 7 or newer"
  );
}

/// A client of a newer protocol is told that it is the newer side, not
/// that it must upgrade to the protocol it already passed.
#[test]
fn newer_protocol_is_rejected_as_too_new() {
  let newer = DAEMON_PROTOCOL_VERSION + 1;
  let line = json!({"type":"command", "id":"c4", "protocol":{"name":DAEMON_PROTOCOL_NAME,"version":newer}, "command":{"type":"list"}}).to_string();
  let err = parse_supervisor_command_line(&line).unwrap_err();
  assert_eq!(
            err.to_string(),
            format!("Daemon command protocol {newer} is newer than this daemon's protocol {DAEMON_PROTOCOL_VERSION}: the client is newer than the daemon")
        );
}

#[test]
fn replay_info_matches_ts() {
  let info = create_daemon_replay_info(None, 5, "legacy");
  assert_eq!(info.status, DaemonReplayStatus::Complete);
  let info = create_daemon_replay_info(
    Some(&DaemonResumeCursor {
      active_session_id: None,
      generation: Some("other".to_string()),
      sequence: Some(2),
      event_sequence: None,
    }),
    5,
    "legacy",
  );
  assert_eq!(info.reason.as_deref(), Some("event_generation_changed"));
  let info = create_daemon_replay_info(
    Some(&DaemonResumeCursor {
      active_session_id: None,
      generation: None,
      sequence: None,
      event_sequence: Some(9),
    }),
    5,
    "legacy",
  );
  assert_eq!(
    info.reason.as_deref(),
    Some("resume_cursor_ahead_of_session")
  );
}

/// The standalone response line byte-orders its keys exactly like the
/// TS daemon wire bytes (`daemon-protocol.ts` `success`/`failure`):
/// id?, type, command, success, then data or error/errorInfo.
#[test]
fn response_line_serializes_in_the_ts_key_order() {
  let success = response_success(Some("k1"), "compact", Some(json!({"x": 1})));
  assert_eq!(
            serde_json::to_string(&response_line(&success)).unwrap(),
            "{\"id\":\"k1\",\"type\":\"response\",\"command\":\"compact\",\"success\":true,\"data\":{\"x\":1}}"
        );
  let failure = response_failure(Some("k2"), "compact", "boom", None);
  assert_eq!(
            serde_json::to_string(&response_line(&failure)).unwrap(),
            "{\"id\":\"k2\",\"type\":\"response\",\"command\":\"compact\",\"success\":false,\"error\":\"boom\"}"
        );
}

/// The zero-copy response-line serializer must be byte-identical to the
/// reference `response_line` + `to_vec` path over every response
/// shape: the worker's wire bytes (and the supervisor's client-line
/// splice riding on them) depend on it.
#[test]
fn response_line_bytes_matches_the_reference_tree_path() {
  let shapes: Vec<DaemonResponse> = vec![
    response_success(Some("k1"), "compact", Some(json!({"x": 1}))),
    response_success(None, "append_custom_message", None),
    response_failure(Some("k2"), "compact", "boom", None),
    response_failure(
      None,
      "attach",
      "refused",
      Some(DaemonErrorInfo::MissingSessionCwd {
        issue: json!({"sessionId": "s1"}),
      }),
    ),
    response_success(
      Some("u1"),
      "get_messages",
      Some(json!({
          "messages": [
              {"role": "user", "content": "quotes \" backslash \\ newline \n tab \t emoji 🚀"},
              {"role": "assistant", "content": ["part one", "part two"]},
              {"role": "custom", "n": 3, "nested": {"deep": [1, 2, {"x": null}]}}
          ],
          "count": 3,
      })),
    ),
    // data wins over error, exactly like the reference match arms
    DaemonResponse {
      id: Some("both".to_string()),
      command: "attach".to_string(),
      success: false,
      data: Some(json!({"a": [1, 2, 3]})),
      error: Some("ignored".to_string()),
      error_info: Some(DaemonErrorInfo::SessionImportFileNotFound {
        file_path: "/tmp/gone.jsonl".to_string(),
      }),
    },
    // a large tree: the size class the clone removal targets
    response_success(
      Some("big"),
      "get_messages",
      Some(json!({
          "messages": (0..10_000)
              .map(|i| json!({"seq": i, "text": "payload line of text", "tags": ["a", "b"]}))
              .collect::<Vec<_>>(),
      })),
    ),
  ];
  for response in &shapes {
    let reference = serde_json::to_vec(&response_line(response)).unwrap();
    assert_eq!(response_line_bytes(response), reference);
  }
  // and the exact TS key order for the canonical success form
  assert_eq!(
            String::from_utf8(response_line_bytes(&shapes[0])).unwrap(),
            "{\"id\":\"k1\",\"type\":\"response\",\"command\":\"compact\",\"success\":true,\"data\":{\"x\":1}}"
        );
}

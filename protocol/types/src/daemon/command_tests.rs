use super::*;

#[test]
fn commands_roundtrip() {
  for wire in [
    r#"{"type":"steer","activeSessionId":"s1","message":"m","content":[{"type":"text","text":"x"}],"streamingBehavior":"steer","queueKey":"q","admissionId":"a1"}"#,
    r#"{"type":"cancel_prompt_admission","activeSessionId":"s1","admissionId":"a1","cancelOwned":true}"#,
    r#"{"type":"worker_register","activeSessionId":"abc123def456","sessionId":"s-uuid","socketPath":"/tmp/w.sock","workerInstanceId":"inst-1","token":"tok","pid":4242}"#,
    r#"{"type":"mark_anthropic_warning_shown","activeSessionId":"s1"}"#,
    r#"{"type":"list_agent_peers","workerToken":"t","scope":"roster"}"#,
    r#"{"type":"agent_reply","activeSessionId":"root","from":"alpha","text":"42","replyId":"r1"}"#,
    r#"{"type":"prompt","activeSessionId":"alpha","message":"what number?","replyTo":"root"}"#,
    r#"{"type":"get_chat_view","activeSessionId":"s1"}"#,
    r#"{"type":"get_memory","activeSessionId":"s1"}"#,
    r#"{"type":"get_memory","activeSessionId":"s1","zoom":{"id":40,"count":8}}"#,
    r#"{"type":"get_memory_tree","activeSessionId":"s1"}"#,
    r#"{"type":"get_memory_tree","activeSessionId":"s1","node":{"id":40,"count":8}}"#,
    r#"{"type":"get_state_tree","activeSessionId":"s1"}"#,
    r#"{"type":"get_state_tree","activeSessionId":"s1","since":12}"#,
    r#"{"type":"get_state_rewind_plan","activeSessionId":"s1","cursor":0}"#,
    r#"{"type":"subscribe_state_tree","activeSessionId":"s1","since":3}"#,
    r#"{"type":"unsubscribe_state_tree","activeSessionId":"s1"}"#,
    r#"{"type":"get_unknown_effects","activeSessionId":"s1"}"#,
    r#"{"type":"resolve_unknown_effect","activeSessionId":"s1","effectId":"tool:c1","resolution":"notRun"}"#,
    r#"{"type":"get_ran_effects","activeSessionId":"s1"}"#,
    r#"{"type":"relay_ran_effect","activeSessionId":"s1","effect":{"key":"s2:c1:0","kind":"shellStep","command":"git push","classes":["exec","net"],"agent":"fix-tests","sessionId":"s2","atMs":5}}"#,
    r#"{"type":"answer_editor_permission","activeSessionId":"s1","requestId":"c1:0","verdict":"unsupported"}"#,
    r#"{"type":"relay_editor_permission","activeSessionId":"s1","request":{"requestId":"c1:0","toolCallId":"c1","command":"git push","classes":["net"],"agent":"fix-tests"}}"#,
    r#"{"type":"set_acceptance","activeSessionId":"s1","checks":[{"kind":"command","command":"cargo test","expect":0,"timeoutMs":60000,"protect":["tests/a.rs"]},{"kind":"judge","condition":"the README says how","evidence":["cat README.md"]}],"maxReturns":2,"intent":false}"#,
    r#"{"type":"set_acceptance","activeSessionId":"s1"}"#,
    r#"{"type":"get_acceptance","activeSessionId":"s1"}"#,
  ] {
    rt::<DaemonCommand>(wire);
  }
}

#[test]
fn omitted_acceptance_fields_use_check_defaults() {
  let command: DaemonCommand = serde_json::from_str(
            r#"{"type":"set_acceptance","activeSessionId":"s1","checks":[{"kind":"command","command":"true"}]}"#,
        )
        .expect("a set_acceptance command");
  let DaemonCommand::SetAcceptance {
    checks,
    max_returns,
    intent,
    ..
  } = command
  else {
    panic!("expected a set_acceptance command");
  };
  assert_eq!(
    checks,
    vec![CheckSpec::Command {
      command: "true".to_owned(),
      expect: 0,
      timeout_ms: None,
      protect: Vec::new(),
      strength: None,
    }]
  );
  assert_eq!((max_returns, intent), (None, None));
}

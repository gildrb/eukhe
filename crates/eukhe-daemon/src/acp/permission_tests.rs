use super::*;

fn request(agent: Option<&str>, classes: Vec<EffectClass>) -> EditorPermissionRequest {
  EditorPermissionRequest {
    request_id: "r1".to_string(),
    tool_call_id: Some("call-1".to_string()),
    command: "git push origin main".to_string(),
    classes,
    agent: agent.map(str::to_string),
  }
}

#[test]
fn the_request_is_the_acp_v1_permission_shape() {
  let params = request_params(
    "s1",
    &request(None, vec![EffectClass::Exec, EffectClass::Net]),
  );
  assert_eq!(
    params,
    json!({
        "sessionId": "s1",
        "toolCall": {
            "toolCallId": "call-1",
            "title": "git push origin main",
            "kind": "execute",
            "status": "pending",
        },
        "options": [
            { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
            { "optionId": "reject", "name": "Reject", "kind": "reject_once" },
        ],
    })
  );
  // A subagent's tool call never reached the editor: the request
  // carries an id of its own, and so does an effect of no tool call.
  let child = request_params("s1", &request(Some("fix-tests"), vec![EffectClass::Net]));
  assert_eq!(child["toolCall"]["toolCallId"], "eukhe-effect-r1");
  assert_eq!(
    child["toolCall"]["title"],
    "git push origin main (subagent fix-tests)"
  );
  assert_eq!(child["toolCall"]["kind"], "fetch");
  let untooled = EditorPermissionRequest {
    tool_call_id: None,
    ..request(None, vec![EffectClass::Unknown])
  };
  assert_eq!(
    request_params("s1", &untooled)["toolCall"]["toolCallId"],
    "eukhe-effect-r1"
  );
}

#[test]
fn the_kind_follows_the_classes() {
  assert_eq!(
    kind(&[EffectClass::Write, EffectClass::Outside]),
    AcpToolKind::Edit
  );
  assert_eq!(
    kind(&[EffectClass::Write, EffectClass::Protected]),
    AcpToolKind::Edit
  );
  assert_eq!(
    kind(&[EffectClass::Read, EffectClass::Secret]),
    AcpToolKind::Other
  );
  assert_eq!(kind(&[EffectClass::Unknown]), AcpToolKind::Other);
}

#[test]
fn only_the_allow_option_allows() {
  let selected =
    |option: &str| Ok(json!({ "outcome": { "outcome": "selected", "optionId": option } }));
  assert_eq!(verdict(&selected("allow")), EditorVerdict::Allow);
  assert_eq!(verdict(&selected("reject")), EditorVerdict::Reject);
  assert_eq!(verdict(&selected("other")), EditorVerdict::Reject);
  assert_eq!(
    verdict(&Ok(json!({ "outcome": { "outcome": "cancelled" } }))),
    EditorVerdict::Reject
  );
  assert_eq!(verdict(&Ok(json!({}))), EditorVerdict::Reject);
  assert_eq!(
    verdict(&Err(
      json!({ "code": -32601, "message": "Method not found" })
    )),
    EditorVerdict::Unsupported
  );
  assert_eq!(
    verdict(&Err(json!({ "code": -32603, "message": "Internal error" }))),
    EditorVerdict::Reject
  );
}

#[tokio::test]
async fn the_editor_leaving_answers_nothing() {
  let requests = std::sync::Arc::new(EditorRequests::default());
  let (sink, mut frames) = tokio::sync::mpsc::unbounded_channel();
  let weak = sink.downgrade();
  let asking = {
    let requests = std::sync::Arc::clone(&requests);
    tokio::spawn(async move { ask_editor(&requests, &weak, &json!({})).await })
  };
  let sent = frames.recv().await.expect("the request reached the editor");
  assert_eq!(sent["method"], "session/request_permission");
  requests.close();
  assert_eq!(asking.await.unwrap(), None);
  // Nothing is asked once the editor left.
  assert_eq!(
    ask_editor(&requests, &sink.downgrade(), &json!({})).await,
    None
  );
  drop(sink);
}

#[tokio::test]
async fn the_answer_settles_its_request() {
  let requests = std::sync::Arc::new(EditorRequests::default());
  let (sink, mut frames) = tokio::sync::mpsc::unbounded_channel();
  let weak = sink.downgrade();
  let asking = {
    let requests = std::sync::Arc::clone(&requests);
    tokio::spawn(async move { ask_editor(&requests, &weak, &json!({})).await })
  };
  let sent = frames.recv().await.expect("the request reached the editor");
  requests.settle(&json!("unknown"), Ok(json!({})));
  requests.settle(
    &sent["id"],
    Ok(json!({ "outcome": { "outcome": "selected", "optionId": "allow" } })),
  );
  assert_eq!(asking.await.unwrap(), Some(EditorVerdict::Allow));
}

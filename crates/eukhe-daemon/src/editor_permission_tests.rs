use super::*;
use tokio::sync::broadcast::{error::TryRecvError, Receiver};

/// A root session's editor questions: no parent, so the relay never
/// runs.
fn permissions(editors: &[&str]) -> EditorPermissions {
  let mut core = SessionCore::test_core("/tmp".to_string());
  core.editor_client_ids = editors.iter().map(ToString::to_string).collect();
  EditorPermissions::new(
    Arc::new(Mutex::new(core)),
    Arc::new(EventPump::new()),
    "sess-1".to_string(),
    Arc::new(|command| panic!("a root session relayed {command}")),
  )
}

fn request(request_id: &str) -> EditorPermissionRequest {
  EditorPermissionRequest {
    request_id: request_id.to_string(),
    tool_call_id: Some("call-1".to_string()),
    command: "git push origin main".to_string(),
    classes: vec![eukhe_types::effects::EffectClass::Net],
    agent: None,
  }
}

/// The question's frame (the asking task runs concurrently).
async fn next_frame(receiver: &mut Receiver<Arc<OutboundFrame>>) -> Value {
  let frame = tokio::time::timeout(std::time::Duration::from_secs(5), receiver.recv())
    .await
    .expect("frame in time")
    .expect("frame");
  assert_eq!(
    frame.outbound_type,
    crate::worker::OutboundType::EditorPermission
  );
  serde_json::from_slice(&frame.payload).unwrap()
}

/// An editor's answer decides; `unsupported` runs the effect and
/// nothing is asked again in the session.
#[tokio::test]
async fn the_editors_answer_decides_and_unsupported_asks_no_more() {
  let permissions = permissions(&["editor"]);
  let mut frames = permissions.events.subscribe();
  let mut verdicts = Vec::new();
  for (id, answer) in [("r1", "reject"), ("r2", "allow"), ("r3", "unsupported")] {
    let asking = tokio::spawn({
      let permissions = permissions.clone();
      let request = request(id);
      async move { permissions.ask(request).await }
    });
    let frame = next_frame(&mut frames).await;
    assert_eq!(
      frame,
      json!({
          "type": "editor_permission",
          "activeSessionId": "sess-1",
          "request": {
              "requestId": id,
              "toolCallId": "call-1",
              "command": "git push origin main",
              "classes": ["net"],
          },
      })
    );
    let answered = permissions.answer(&json!({ "requestId": id, "verdict": answer }));
    assert_eq!(answered, response_success(None, ANSWER_COMMAND, None));
    verdicts.push(asking.await.unwrap());
  }
  verdicts.push(permissions.ask(request("r4")).await);
  assert_eq!(
    (verdicts, frames.try_recv().err()),
    (
      vec![
        EditorVerdict::Reject,
        EditorVerdict::Allow,
        EditorVerdict::Unsupported,
        EditorVerdict::Allow,
      ],
      Some(TryRecvError::Empty)
    )
  );
}

/// With no editor attached nothing is asked: the effect runs.
#[tokio::test]
async fn with_no_editor_the_effect_runs_unasked() {
  let permissions = permissions(&[]);
  let mut frames = permissions.events.subscribe();
  assert_eq!(
    (
      permissions.ask(request("r1")).await,
      frames.try_recv().err()
    ),
    (EditorVerdict::Allow, Some(TryRecvError::Empty))
  );
}

/// The last editor detaches unanswered: the effect runs, and a late
/// answer finds no question.
#[tokio::test]
async fn the_last_editor_detaching_unanswered_runs_the_effect() {
  let permissions = permissions(&["editor"]);
  let mut frames = permissions.events.subscribe();
  let asking = tokio::spawn({
    let permissions = permissions.clone();
    async move { permissions.ask(request("r1")).await }
  });
  next_frame(&mut frames).await;
  {
    let mut core = permissions.core.lock().unwrap();
    core.editor_client_ids.clear();
    permissions.detached(&core);
  }
  assert_eq!(
    (
      asking.await.unwrap(),
      permissions
        .answer(&json!({ "requestId": "r1", "verdict": "reject" }))
        .success
    ),
    (EditorVerdict::Allow, false)
  );
}

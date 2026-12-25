use super::*;
use crate::durable_test_support::{ask, cx, hosted, Fixture};

fn written_path(response: &DaemonResponse) -> String {
  assert!(response.success, "export failed: {:?}", response.error);
  response
    .data
    .as_ref()
    .and_then(|data| data.get("path"))
    .and_then(Value::as_str)
    .expect("path in response")
    .to_string()
}

async fn exports_with_turn(fixture: &Fixture) -> (ExportCommands, SessionSlot) {
  let slot = SessionSlot::default();
  let session = hosted(fixture).await;
  slot.replace(std::sync::Arc::clone(&session));
  ask(fixture, &session.main().expect("main"), "hi", "hello").await;
  (ExportCommands::new(slot.clone()), slot)
}

async fn close(slot: &SessionSlot) {
  if let Some(session) = slot.take() {
    session.close(cx()).await.expect("close");
  }
}

/// The HTML export writes the given path and renders the template.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn export_html_writes_the_session_data() {
  let fixture = Fixture::new();
  let (exports, slot) = exports_with_turn(&fixture).await;
  let out = fixture.cwd.join("export.html");
  let response = exports
    .export_html(&json!({ "outputPath": out.display().to_string() }))
    .await;
  assert_eq!(written_path(&response), out.display().to_string());
  let html = std::fs::read_to_string(&out).expect("read export");
  assert!(html.contains("Session Export"));
  assert!(html.contains("--accent:"));
  close(&slot).await;
}

/// The JSONL export re-chains the transcript linearly under a fresh
/// header, and resolves relative paths against the session cwd.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn export_jsonl_rechains_the_transcript() {
  let fixture = Fixture::new();
  let (exports, slot) = exports_with_turn(&fixture).await;
  let response = exports
    .export_jsonl(&json!({ "outputPath": "out/session.jsonl" }))
    .await;
  let path = written_path(&response);
  assert_eq!(
    path,
    fixture.cwd.join("out/session.jsonl").display().to_string()
  );
  let body = std::fs::read_to_string(&path).expect("read export");
  let lines: Vec<Value> = body
    .lines()
    .map(|line| serde_json::from_str(line).expect("json line"))
    .collect();
  assert_eq!(lines[0]["type"], "session");
  assert_eq!(lines[0]["cwd"], fixture.cwd.display().to_string());
  let messages: Vec<&Value> = lines[1..]
    .iter()
    .filter(|line| line["type"] == "message")
    .collect();
  assert_eq!(messages.len(), 2, "{lines:?}");
  assert_eq!(messages[0]["message"]["role"], "user");
  assert_eq!(messages[1]["message"]["role"], "assistant");
  // One linear chain: each line's parent is the line before it.
  for pair in lines[1..].windows(2) {
    assert_eq!(pair[1]["parentId"], pair[0]["id"], "{lines:?}");
  }
  close(&slot).await;
}

/// Before `create` there is nothing to export: the TS initializing error.
#[tokio::test]
async fn export_requires_the_session() {
  let exports = ExportCommands::new(SessionSlot::default());
  let response = exports.export_html(&json!({})).await;
  assert!(!response.success);
  assert_eq!(
    response.error.as_deref(),
    Some("Session is still initializing")
  );
}

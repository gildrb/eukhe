use super::*;

fn question() -> Value {
  json!({
    "message": "what number?",
    "replyTo": "root",
    "replyToSessionId": "original",
    "replyToSessionFile": "/sessions/original",
  })
}

#[tokio::test]
async fn a_cleared_held_question_cannot_claim_an_unrelated_answer() -> anyhow::Result<()> {
  let (_dir, worker) =
    crate::durable_test_support::created_worker("alpha", json!(["private"])).await;
  let mut lease = json!({ "clientId": "client", "leaseKey": "pause" });
  let paused = worker.dispatch("acquire_session_input_pause", &lease).await;
  assert!(paused.success, "{paused:?}");
  lease["pauseId"] = paused.data.ok_or_else(|| anyhow::anyhow!("no pause"))?["pauseId"].clone();
  let held = worker.dispatch("prompt", &question()).await;
  assert!(held.success, "{held:?}");
  let cleared = worker.dispatch("clear_queue", &json!({})).await;
  assert!(cleared.success, "{cleared:?}");
  let released = worker.dispatch("release_session_input_pause", &lease).await;
  assert!(released.success, "{released:?}");
  let response = worker
    .dispatch("prompt_and_wait", &json!({ "message": "what number?" }))
    .await;
  assert!(response.success, "{response:?}");
  let entries = crate::durable_test_support::worker_entries(&worker).await;
  let (owed, marker) = entries
    .iter()
    .find_map(|row| OwedReply::from_entry(row).map(|owed| (owed, row)))
    .ok_or_else(|| anyhow::anyhow!("missing owed reply"))?;
  let hosted = worker.ready_session()?;
  assert_eq!(owed.answered_turn(hosted.harness(), marker).await?, None);
  let last = worker.dispatch("get_last_assistant_text", &json!({})).await;
  assert_eq!(last.data, Some(json!({ "text": "private" })));
  Ok(())
}

#[tokio::test]
async fn a_late_reply_cannot_follow_a_worker_to_another_session() -> anyhow::Result<()> {
  let (_dir, worker) = crate::durable_test_support::created_worker("root", json!(["unused"])).await;
  let hosted = worker.ready_session()?;
  let mut reply = json!({
    "activeSessionId": "root", "from": "alpha", "text": "private", "replyId": "late",
    "expectedSessionId": hosted.session_id(), "expectedSessionFile": hosted.storage_dir(),
  });
  drop(hosted);
  let switched = worker.dispatch("new_session", &json!({})).await;
  assert!(switched.success, "{switched:?}");
  let rejected = worker.dispatch("agent_reply", &reply).await;
  assert!(!rejected.success, "{rejected:?}");
  reply["expectedSessionId"] = json!(worker.ready_session()?.session_id());
  reply["expectedSessionFile"] = json!("/elsewhere");
  let rejected = worker.dispatch("agent_reply", &reply).await;
  assert!(!rejected.success, "{rejected:?}");
  let rows = crate::durable_test_support::worker_rows(&worker, CUSTOM_ENTRY.kind()).await;
  assert!(rows
    .iter()
    .all(|row| row["customType"] != AGENT_REPLY_CUSTOM_TYPE));
  Ok(())
}

#[tokio::test]
async fn a_scheduled_reply_keeps_the_answering_session() -> anyhow::Result<()> {
  use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

  let (dir, worker) =
    crate::durable_test_support::created_worker("alpha", json!(["42", "private"])).await;
  let response = worker.dispatch("prompt_and_wait", &question()).await;
  assert!(response.success, "{response:?}");
  let response = worker
    .dispatch("prompt_and_wait", &json!({ "message": "unrelated" }))
    .await;
  assert!(response.success, "{response:?}");
  let mut worker = Arc::into_inner(worker).ok_or_else(|| anyhow::anyhow!("shared worker"))?;
  let socket = dir.path().join("supervisor.sock");
  let listener = tokio::net::UnixListener::bind(&socket)?;
  worker.agent_replies = Arc::new(AgentReplies::new(socket));
  worker.deliver_owed_reply();
  lock_core(&worker.core).session_name = Some("beta".to_owned());

  let (stream, _) = tokio::time::timeout(DELIVERY_TIMEOUT, listener.accept()).await??;
  let (reader, mut writer) = stream.into_split();
  writer.write_all(b"{\"type\":\"daemon_hello\"}\n").await?;
  let mut line = String::new();
  BufReader::new(reader).read_line(&mut line).await?;
  let request: Value = serde_json::from_str(&line)?;
  let command = &request["command"];
  assert_eq!(command["activeSessionId"], "root");
  assert_eq!(command["expectedSessionId"], "original");
  assert_eq!(command["expectedSessionFile"], "/sessions/original");
  assert_eq!(command["from"], "alpha");
  assert_eq!(command["text"], "42");
  let response = crate::protocol::response_line(&crate::protocol::response_success(
    request["id"].as_str(),
    "agent_reply",
    None,
  ));
  writer.write_all(format!("{response}\n").as_bytes()).await?;
  Ok(())
}

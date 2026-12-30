use super::*;

fn owed(id: &str) -> Value {
  json!({ "role": "custom", "customType": AGENT_REPLY_OWED_CUSTOM_TYPE, "display": false,
                "content": "", "details": { "id": id, "replyTo": "root" } })
}

fn user(text: &str) -> Value {
  json!({ "role": "user", "content": text })
}

fn assistant(text: &str, stop: &str) -> Value {
  json!({ "role": "assistant", "stopReason": stop,
                "content": [{ "type": "text", "text": text }] })
}

/// The latest owed reply's answer is the last stopped assistant text of
/// the run its input started: tool-use turns are not answers, and the
/// next input closes the window.
#[test]
fn the_answer_is_the_last_stop_text_before_the_next_input() {
  let reply = |id: &str| OwedReply {
    id: id.to_string(),
    reply_to: "root".to_string(),
  };
  let cases = [
    vec![],
    vec![owed("r1"), user("what number?")],
    vec![
      owed("r1"),
      user("what number?"),
      assistant("checking", "toolUse"),
      assistant("I reported 42.", "stop"),
      user("unrelated"),
      assistant("later answer", "stop"),
    ],
    vec![
      owed("r1"),
      user("old"),
      assistant("old answer", "stop"),
      owed("r2"),
      user("new"),
      assistant("  ", "stop"),
    ],
  ];
  assert_eq!(
    cases
      .iter()
      .map(|messages| latest_owed_reply(messages))
      .collect::<Vec<_>>(),
    vec![
      None,
      Some((reply("r1"), None)),
      Some((reply("r1"), Some("I reported 42.".to_string()))),
      Some((reply("r2"), None)),
    ]
  );
}

#[tokio::test]
async fn a_scheduled_reply_keeps_the_answering_session() -> anyhow::Result<()> {
  use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

  let (dir, worker) = crate::durable_test_support::created_worker("alpha", json!(["42"])).await;
  let response = worker
    .dispatch(
      "prompt_and_wait",
      &json!({ "message": "what number?", "replyTo": "root" }),
    )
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

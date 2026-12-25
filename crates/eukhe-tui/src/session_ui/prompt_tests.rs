use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::*;

fn order(client: &DaemonClient, text: &str, session_command: bool) -> PromptOrder {
  PromptOrder {
    client: client.clone(),
    active_session_id: "s1".to_string(),
    session_id: "durable-1".to_string(),
    text: text.to_string(),
    behavior: SubmitBehavior::Steer,
    images: None,
    stashed_images: Vec::new(),
    stash_to_restore: None,
    expected_turn_end: (!session_command).then_some(1),
    session_command,
    generation: 0,
    rebind_available: true,
  }
}

/// A session command whose run outlasts the ack cap (a `/compact` on a
/// stalled summarizer) holds the submits typed after it for the cap at
/// most, as the ack cap did, and still settles with its real answer
/// instead of a lost-ack row.
#[tokio::test]
async fn a_long_session_command_holds_later_submits_for_the_ack_cap_at_most() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("d.sock");
  let listener = tokio::net::UnixListener::bind(&socket).expect("bind");
  let (finish_tx, finish_rx) = tokio::sync::oneshot::channel::<()>();
  // A daemon that admits a turn prompt at once and answers the
  // session command only when the test finishes it.
  tokio::spawn(async move {
    let (stream, _) = listener.accept().await.expect("accept");
    let (reader, writer) = stream.into_split();
    let writer = std::sync::Arc::new(tokio::sync::Mutex::new(writer));
    let mut reader = BufReader::new(reader);
    let mut hello = json!({
        "type": "daemon_hello",
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "clientId": "srv",
        "serverCapabilities": [],
    })
    .to_string();
    hello.push('\n');
    writer
      .lock()
      .await
      .write_all(hello.as_bytes())
      .await
      .expect("hello");
    let mut finish = Some(finish_rx);
    let mut line = String::new();
    loop {
      line.clear();
      match reader.read_line(&mut line).await {
        Ok(0) | Err(_) => break,
        Ok(_) => {}
      }
      let envelope: Value = serde_json::from_str(line.trim()).expect("envelope");
      if envelope["command"]["type"] != "prompt" {
        continue;
      }
      let mut answer = json!({
          "type": "response",
          "id": envelope["id"],
          "command": "prompt",
          "success": true,
          "data": {},
      })
      .to_string();
      answer.push('\n');
      let writer = std::sync::Arc::clone(&writer);
      let hold = (envelope["command"]["message"] == "/compact")
        .then(|| finish.take())
        .flatten();
      tokio::spawn(async move {
        if let Some(hold) = hold {
          let _ = hold.await;
        }
        let _ = writer.lock().await.write_all(answer.as_bytes()).await;
      });
    }
  });
  let (client, _events) = DaemonClient::connect(&socket).await.expect("connect");
  let (orders_tx, orders_rx) = mpsc::unbounded_channel();
  let (notes_tx, mut notes) = mpsc::unbounded_channel();
  tokio::spawn(SessionUi::prompt_submit_worker(orders_rx, notes_tx));
  orders_tx
    .send(order(&client, "/compact", true))
    .expect("order the command");
  orders_tx
    .send(order(&client, "after the command", false))
    .expect("order the turn prompt");

  let bound = Duration::from_millis(UI_REQUEST_TIMEOUT_MS + 10_000);
  let first = tokio::time::timeout(bound, notes.recv())
    .await
    .expect("the later submit settled within the ack cap")
    .expect("a note");
  assert_eq!(first.text, "after the command");
  assert!(first.result.is_ok(), "{:?}", first.result);
  assert!(
    notes.try_recv().is_err(),
    "the command is still running: no lost-ack row"
  );

  finish_tx.send(()).expect("finish the command");
  let command = tokio::time::timeout(Duration::from_secs(10), notes.recv())
    .await
    .expect("the command settled")
    .expect("a note");
  assert_eq!(command.text, "/compact");
  assert!(command.result.is_ok(), "{:?}", command.result);
  client.close();
}

/// A `/b` message is the principal's message, not a slash command;
/// `/budget` and a plain message are not `/b` messages.
#[test]
fn a_b_prefix_routes_the_message_to_the_daemon() {
  assert_eq!(
    [
      "/b quick fix the parser",
      "/b cost=2 fix it",
      "/b cost=1 cost=2 fix it",
      "\u{ff0f}b quick fix it",
      "/budget",
      "/btw why",
      "fix the parser",
    ]
    .map(has_run_prefix),
    [true, true, true, true, false, false, false]
  );
}

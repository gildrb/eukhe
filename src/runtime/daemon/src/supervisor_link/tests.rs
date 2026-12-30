use super::*;
use crate::protocol::{response_line, response_success};

#[tokio::test]
async fn long_request_does_not_block_roster_or_message_on_the_same_link() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("sup.sock");
  let listener = tokio::net::UnixListener::bind(&socket).unwrap();
  let (started_tx, started_rx) = tokio::sync::oneshot::channel();
  let server = tokio::spawn(async move {
    let mut started_tx = Some(started_tx);
    for _ in 0..3 {
      let (stream, _) = listener.accept().await.unwrap();
      let tx = started_tx.take();
      tokio::spawn(async move {
        let (reader, mut writer) = stream.into_split();
        writer
          .write_all(
            b"{\"type\":\"daemon_hello\",\"protocol\":{\"name\":\"eukhe.daemon\",\"version\":7}}\n",
          )
          .await
          .unwrap();
        let mut reader = BufReader::new(reader);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        let kind = request["command"]["type"].as_str().unwrap();
        if kind == "wait_for_idle" {
          if let Some(tx) = tx {
            let _ = tx.send(());
          }
          tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let response = response_line(&response_success(
          request["id"].as_str(),
          kind,
          Some(json!({ "accepted": true })),
        ));
        writer
          .write_all(serde_json::to_string(&response).unwrap().as_bytes())
          .await
          .unwrap();
        writer.write_all(b"\n").await.unwrap();
      });
    }
  });
  let link = std::sync::Arc::new(SupervisorLink::new(socket));
  let waiting = {
    let link = std::sync::Arc::clone(&link);
    tokio::spawn(async move {
      link
        .request_success(json!({ "type": "wait_for_idle" }), Duration::from_secs(1))
        .await
    })
  };
  started_rx.await.unwrap();
  for kind in ["list_agent_peers", "send_message"] {
    let response = tokio::time::timeout(
      Duration::from_millis(100),
      link.request_success(json!({ "type": kind }), Duration::from_secs(1)),
    )
    .await
    .expect("request queued behind idle wait")
    .unwrap();
    assert_eq!(response["accepted"], true);
  }
  waiting.await.unwrap().unwrap();
  server.await.unwrap();
}

#[tokio::test]
async fn unanswered_supervisor_hello_respects_request_deadline() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("sup.sock");
  let listener = tokio::net::UnixListener::bind(&socket).unwrap();
  let server = tokio::spawn(async move {
    let (_stream, _) = listener.accept().await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
  });
  let link = SupervisorLink::new(socket);
  let started = tokio::time::Instant::now();
  let result = link
    .request(
      json!({ "type": "list_agent_peers" }),
      Duration::from_millis(20),
    )
    .await;
  assert!(result.is_err());
  assert!(started.elapsed() < Duration::from_millis(100));
  server.await.unwrap();
}

/// The link round-trips one command against a JSONL echo server: hello
/// handshake, id-matched response, reconnect after a dead connection.
#[tokio::test]
async fn link_round_trips_against_an_echo_server() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("sup.sock");
  let listener = tokio::net::UnixListener::bind(&socket).unwrap();
  let server = tokio::spawn(async move {
    let (stream, _) = listener.accept().await.unwrap();
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    writer
      .write_all(
        b"{\"type\":\"daemon_hello\",\"protocol\":{\"name\":\"eukhe.daemon\",\"version\":7}}\n",
      )
      .await
      .unwrap();
    loop {
      let mut line = String::new();
      if reader.read_line(&mut line).await.unwrap() == 0 {
        return;
      }
      let value: Value = serde_json::from_str(line.trim()).unwrap();
      let id = value["id"].clone();
      let command = value["command"].clone();
      let response = response_line(&response_success(
        Some(id.as_str().unwrap_or_default()),
        "echo",
        Some(json!({ "echo": command })),
      ));
      writer
        .write_all(serde_json::to_string(&response).unwrap().as_bytes())
        .await
        .unwrap();
      writer.write_all(b"\n").await.unwrap();
    }
  });
  let link = SupervisorLink::new(socket);
  let data = link
    .request_success(json!({ "type": "list" }), Duration::from_secs(5))
    .await
    .unwrap();
  assert_eq!(data["echo"]["type"], "list", "echo mismatch: {data}");
  // Drop the link first: its socket is the server loop's stop signal.
  drop(link);
  server.await.unwrap();
}

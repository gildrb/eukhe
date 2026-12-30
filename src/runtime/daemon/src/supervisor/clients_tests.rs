use super::*;
use crate::supervisor::registry::OWNED_WORKER_DISCONNECT_GRACE;
use crate::supervisor::SupervisorOptions;
use eukhe_platform::transport::TransportStream;
use eukhe_types::daemon::DaemonWorkerDescriptor;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

/// A shutdown or restart request is attributable from the daemon log
/// alone (the field diagnosis's ask: the stop that killed the fleet
/// twice was unattributable until the wire was reconstructed): the
/// request's client id and command id land in the log the moment the
/// drain commits. Drives a real connection loop (`handle_client`)
/// with a protocol-7 command envelope.
#[tokio::test]
async fn a_shutdown_request_logs_its_client() {
  let dir = tempfile::TempDir::new().unwrap();
  let options = SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  };
  let log_path = crate::paths::daemon_log_path(&options.socket_path, &options.agent_dir);
  let supervisor = Arc::new(Supervisor::new(options).expect("supervisor"));
  let (server_side, client_side) = tokio::net::UnixStream::pair().expect("socket pair");
  let connection = {
    let supervisor = Arc::clone(&supervisor);
    let stream: Box<dyn TransportStream> = Box::new(server_side);
    tokio::spawn(async move { supervisor.handle_client(stream).await })
  };
  let (client_read, mut client_write) = client_side.into_split();
  let mut client = BufReader::new(client_read);
  let mut hello = String::new();
  client.read_line(&mut hello).await.expect("hello line");
  assert!(
    hello.contains("\"type\":\"daemon_hello\""),
    "the greeting: {hello}"
  );
  let envelope = json!({
      "type": "command",
      "id": "stop-1",
      "protocol": {"name": "eukhe.daemon", "version": 7},
      "clientId": "test-client",
      "command": {"type": "shutdown", "force": true, "id": "stop-1"},
  });
  client_write
    .write_all((serde_json::to_string(&envelope).unwrap() + "\n").as_bytes())
    .await
    .expect("send the shutdown envelope");
  let deadline = std::time::Instant::now() + Duration::from_secs(2);
  let log = loop {
    let log = std::fs::read_to_string(&log_path).unwrap_or_default();
    if log.contains("shutdown requested by client") {
      break log;
    }
    assert!(
      std::time::Instant::now() < deadline,
      "the shutdown request was never logged; log: {log}"
    );
    tokio::time::sleep(Duration::from_millis(10)).await;
  };
  assert!(
    log.contains("shutdown requested by client test-client (command stop-1)"),
    "the log names the requesting client and its command: {log}"
  );
  connection.abort();
}

/// A client that falls behind the shared event ring loses events (the
/// broadcast's defined backpressure), but never silently anymore
/// (finding 4a): the loss becomes a durable daemon-log line naming the
/// client and the dropped count. Drives a real connection loop
/// (`handle_client`) over a real socket pair with a flooded ring.
#[tokio::test]
async fn a_lagged_client_event_stream_is_logged() {
  use tokio::io::AsyncReadExt as _;
  let dir = tempfile::TempDir::new().unwrap();
  let options = SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  };
  let log_path = crate::paths::daemon_log_path(&options.socket_path, &options.agent_dir);
  let supervisor = Arc::new(Supervisor::new(options).expect("supervisor"));
  let (server_side, client_side) = tokio::net::UnixStream::pair().expect("socket pair");
  // The test's client only reads; its write half stays held so the
  // connection's writes fail only when the test ends.
  let (client_read, _client_write) = client_side.into_split();
  let connection = {
    let supervisor = Arc::clone(&supervisor);
    let stream: Box<dyn TransportStream> = Box::new(server_side);
    tokio::spawn(async move { supervisor.handle_client(stream).await })
  };
  // The handshake greeting arrives before the loop's first poll.
  let mut client = BufReader::new(client_read);
  let mut hello = String::new();
  client.read_line(&mut hello).await.expect("hello line");
  assert!(
    hello.contains("\"type\":\"daemon_hello\""),
    "the greeting: {hello}"
  );
  let deadline = std::time::Instant::now() + Duration::from_secs(2);
  while supervisor.events.receiver_count() == 0 {
    assert!(
      std::time::Instant::now() < deadline,
      "the connection loop never subscribed"
    );
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  let capacity = crate::transport::backpressure::EVENT_RING_CAPACITY;
  let padding = "x".repeat(2048);
  let flood = capacity + 2048;
  for index in 0..flood {
    let _ = supervisor.events.send((
      ClientRouting::Broadcast,
      std::sync::Arc::new(json!({
          "type": "session_event", "index": index, "padding": padding
      })),
    ));
  }
  let mut buffer = vec![0u8; 64 * 1024];
  let deadline = std::time::Instant::now() + Duration::from_secs(5);
  let log = loop {
    let log = std::fs::read_to_string(&log_path).unwrap_or_default();
    if log.contains("lagged on the event ring") {
      break log;
    }
    assert!(
      std::time::Instant::now() < deadline,
      "the lagged drain was never logged; log: {log}"
    );
    match tokio::time::timeout(Duration::from_millis(150), client.read(&mut buffer)).await {
      Ok(Ok(_) | Err(_)) => {}
      Err(_) => tokio::time::sleep(Duration::from_millis(25)).await,
    }
  };
  let line = log
    .lines()
    .rev()
    .find(|line| line.contains("lagged on the event ring"))
    .expect("the lag line");
  assert!(
    line.contains("events dropped"),
    "the log names the dropped count: {line}"
  );
  connection.abort();
}

async fn open_as(
  supervisor: &Arc<Supervisor>,
  client_id: &str,
) -> (
  tokio::task::JoinHandle<Result<()>>,
  tokio::net::unix::OwnedWriteHalf,
  BufReader<tokio::net::unix::OwnedReadHalf>,
) {
  let (server_side, client_side) = tokio::net::UnixStream::pair().expect("socket pair");
  let connection = {
    let supervisor = Arc::clone(supervisor);
    let stream: Box<dyn TransportStream> = Box::new(server_side);
    tokio::spawn(async move { supervisor.handle_client(stream).await })
  };
  let (client_read, mut client_write) = client_side.into_split();
  let mut client = BufReader::new(client_read);
  let mut hello = String::new();
  client.read_line(&mut hello).await.expect("hello line");
  let envelope = json!({
      "type": "command",
      "id": format!("{client_id}-command"),
      "protocol": {"name": "eukhe.daemon", "version": 7},
      "clientId": client_id,
      "command": {"type": "roster_unsubscribe", "id": format!("{client_id}-command")},
  });
  client_write
    .write_all((serde_json::to_string(&envelope).unwrap() + "\n").as_bytes())
    .await
    .expect("send the id envelope");
  let mut response = String::new();
  client.read_line(&mut response).await.expect("the response");
  assert!(
    response.contains("\"success\":true"),
    "the roster_unsubscribe response: {response}"
  );
  (connection, client_write, client)
}

async fn connect_as(
  supervisor: &Arc<Supervisor>,
  client_id: &str,
) -> (
  tokio::task::JoinHandle<Result<()>>,
  tokio::net::unix::OwnedWriteHalf,
) {
  let (connection, client_write, _client) = open_as(supervisor, client_id).await;
  (connection, client_write)
}

async fn switch_client_id(
  client_write: &mut tokio::net::unix::OwnedWriteHalf,
  client: &mut BufReader<tokio::net::unix::OwnedReadHalf>,
  client_id: &str,
) {
  let envelope = json!({
      "type": "command",
      "id": format!("{client_id}-switch"),
      "protocol": {"name": "eukhe.daemon", "version": 7},
      "clientId": client_id,
      "command": {"type": "roster_unsubscribe", "id": format!("{client_id}-switch")},
  });
  client_write
    .write_all((serde_json::to_string(&envelope).unwrap() + "\n").as_bytes())
    .await
    .expect("send the switch envelope");
  let mut response = String::new();
  client
    .read_line(&mut response)
    .await
    .expect("the switch response");
  assert!(
    response.contains("\"success\":true"),
    "the roster_unsubscribe response: {response}"
  );
}

#[tokio::test]
async fn writing_a_reply_does_not_discard_a_partial_identity_switch() -> Result<()> {
  let dir = tempfile::TempDir::new()?;
  let supervisor = Arc::new(Supervisor::new(SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  })?);
  let (connection, mut write, mut reader) = open_as(&supervisor, "first").await;
  let old = owned_resident(dir.path(), "old", "first");
  supervisor.publish_worker(&old).await;
  let command = |id: &str| {
    json!({
      "type": "command",
      "id": id,
      "protocol": {"name": "eukhe.daemon", "version": 7},
      "clientId": id,
      "command": {"type": "roster_unsubscribe", "id": id},
    })
  };
  let second = command("second").to_string();
  let (prefix, suffix) = second.split_at(second.len() / 2);
  let batch = format!("{}\n{prefix}", command("first"));
  write.write_all(batch.as_bytes()).await?;
  let mut response = String::new();
  reader.read_line(&mut response).await?;
  assert_eq!(serde_json::from_str::<Value>(&response)?["id"], "first");
  write_raw_line(&mut write, format!("{suffix}\n").as_bytes()).await?;
  response.clear();
  reader.read_line(&mut response).await?;
  let response = serde_json::from_str::<Value>(&response)?;
  assert_eq!(response["id"], "second");
  assert_eq!(response["success"], true);
  assert!(supervisor.registry.cleanup_armed(&old));
  drop(write);
  connection.await??;
  Ok(())
}

#[tokio::test]
async fn pipelined_prompts_reserve_the_first_admission_before_dispatch() -> Result<()> {
  let dir = tempfile::TempDir::new()?;
  let supervisor = Arc::new(Supervisor::new(SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  })?);
  let (connection, mut write, mut reader) = open_as(&supervisor, "owner").await;
  let mut batch = String::new();
  for id in ["prompt", "prompt_and_wait"] {
    let envelope = json!({
      "type": "command",
      "id": id,
      "protocol": {"name": "eukhe.daemon", "version": 7},
      "command": {
        "type": id, "id": id, "activeSessionId": "missing",
        "admissionId": "same", "message": "hello"
      }
    });
    batch.push_str(&envelope.to_string());
    batch.push('\n');
  }
  write.write_all(batch.as_bytes()).await?;
  let mut replies = serde_json::Map::new();
  for _ in 0..2 {
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line)).await??;
    let response: Value = serde_json::from_str(&line)?;
    let id = response["id"]
      .as_str()
      .ok_or_else(|| anyhow::anyhow!("missing response id"))?;
    replies.insert(id.to_owned(), response["error"].clone());
  }
  assert_eq!(replies["prompt"], "Unknown active session: missing");
  assert_eq!(
    replies["prompt_and_wait"],
    "Prompt admission id is already in use: same"
  );
  drop(write);
  connection.await??;
  Ok(())
}

#[tokio::test]
async fn overlapping_requests_keep_wire_order_identity_even_after_a_switch() -> Result<()> {
  let dir = tempfile::TempDir::new()?;
  let supervisor = Arc::new(Supervisor::new(SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  })?);
  let (connection, mut write, mut reader) = open_as(&supervisor, "owner-a").await;
  let old = owned_resident(dir.path(), "old", "owner-a");
  let new = owned_resident(dir.path(), "new", "owner-b");
  supervisor.publish_worker(&old).await;
  supervisor.publish_worker(&new).await;
  let locked = old.descriptor.lock().await;
  for (id, mut command, client) in [
    (
      "invalid",
      json!({"type": "not_a_command"}),
      Some("invalid-owner"),
    ),
    (
      "old",
      json!({"type": "promote_owned_session", "activeSessionId": "old"}),
      None,
    ),
    (
      "switch",
      json!({"type": "roster_unsubscribe"}),
      Some("owner-b"),
    ),
    (
      "new",
      json!({"type": "promote_owned_session", "activeSessionId": "new"}),
      None,
    ),
  ] {
    command["id"] = json!(id);
    let mut envelope = json!({
      "type": "command",
      "id": id,
      "protocol": {"name": "eukhe.daemon", "version": 7},
      "command": command,
    });
    if let Some(client) = client {
      envelope["clientId"] = json!(client);
    }
    write_line(&mut write, &envelope).await?;
  }
  let mut replies = std::collections::HashMap::new();
  let mut locked = Some(locked);
  tokio::time::timeout(Duration::from_secs(5), async {
    while replies.len() < 4 {
      let mut line = String::new();
      assert_ne!(reader.read_line(&mut line).await?, 0);
      let response: Value = serde_json::from_str(&line)?;
      if response["id"] == "switch" {
        locked.take();
      }
      replies.insert(
        response["id"]
          .as_str()
          .ok_or_else(|| anyhow::anyhow!("missing response id"))?
          .to_owned(),
        response,
      );
    }
    Ok::<_, anyhow::Error>(())
  })
  .await??;
  assert_eq!(replies["invalid"]["success"], false);
  for id in ["old", "switch", "new"] {
    assert_eq!(replies[id]["success"], true, "{replies:?}");
  }
  assert_eq!(
    old.descriptor.lock().await.rest["promotedOwnerClientId"],
    "owner-a"
  );
  assert_eq!(
    new.descriptor.lock().await.rest["promotedOwnerClientId"],
    "owner-b"
  );
  drop(write);
  connection.await??;
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE + Duration::from_secs(1)).await;
  assert!(supervisor.registry.get("old").await.is_some());
  assert!(supervisor.registry.get("new").await.is_some());
  Ok(())
}

#[tokio::test]
async fn a_worker_published_after_its_owner_disconnects_gets_its_own_grace() -> Result<()> {
  let dir = tempfile::TempDir::new()?;
  let supervisor = Arc::new(Supervisor::new(SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  })?);
  let (connection, write) = connect_as(&supervisor, "owner").await;
  let early = owned_resident(dir.path(), "early", "owner");
  let late = owned_resident(dir.path(), "late", "owner");
  supervisor.publish_worker(&early).await;
  drop(write);
  connection.await??;
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE / 2).await;
  supervisor.publish_worker(&late).await;
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE / 2 + Duration::from_secs(1)).await;
  wait_until_removed(&supervisor, "early").await?;
  assert!(supervisor.registry.get("late").await.is_some());
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE / 2).await;
  wait_until_removed(&supervisor, "late").await
}

async fn wait_until_removed(supervisor: &Supervisor, id: &str) -> Result<()> {
  tokio::time::timeout(Duration::from_secs(5), async {
    while supervisor.registry.get(id).await.is_some() {
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  })
  .await?;
  Ok(())
}

#[tokio::test]
async fn expired_cleanup_cannot_consume_the_next_disconnect_grace() -> Result<()> {
  let dir = tempfile::TempDir::new()?;
  let supervisor = Arc::new(Supervisor::new(SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  })?);
  let resident = owned_resident(dir.path(), "reused", "owner");
  let (first, write) = connect_as(&supervisor, "owner").await;
  supervisor.publish_worker(&resident).await;
  drop(write);
  first.await??;
  let guard = resident.descriptor.lock().await;
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE + Duration::from_secs(1)).await;
  tokio::time::timeout(Duration::from_secs(1), async {
    while supervisor.registry.cleanup_armed(&resident) {
      tokio::time::sleep(Duration::from_millis(1)).await;
    }
  })
  .await?;
  let (second, write) = connect_as(&supervisor, "owner").await;
  drop(write);
  second.await??;
  drop(guard);
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE.saturating_sub(Duration::from_secs(1))).await;
  assert!(resident.descriptor.lock().await.stop_requested_at.is_none());
  assert!(supervisor.registry.get("reused").await.is_some());
  tokio::time::advance(Duration::from_secs(2)).await;
  wait_until_removed(&supervisor, "reused").await
}

#[tokio::test]
async fn cancelled_connection_releases_only_its_current_worker() -> Result<()> {
  let dir = tempfile::TempDir::new()?;
  let supervisor = Arc::new(Supervisor::new(SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  })?);
  let (connection, _write) = connect_as(&supervisor, "owner").await;
  let old = owned_resident(dir.path(), "same-id", "owner");
  supervisor.publish_worker(&old).await;
  let released = owned_resident(dir.path(), "released", "owner");
  supervisor.publish_worker(&released).await;
  connection.abort();
  assert!(connection.await.is_err_and(|error| error.is_cancelled()));
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE / 2).await;
  let replacement = owned_resident(dir.path(), "same-id", "new-owner");
  supervisor.publish_worker(&replacement).await;
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE / 2 + Duration::from_secs(1)).await;
  wait_until_removed(&supervisor, "released").await?;
  assert!(old.descriptor.lock().await.stop_requested_at.is_none());
  assert!(replacement
    .descriptor
    .lock()
    .await
    .stop_requested_at
    .is_none());
  assert!(supervisor.registry.get("same-id").await.is_some());
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE / 2).await;
  wait_until_removed(&supervisor, "same-id").await
}

#[tokio::test]
async fn switching_identity_starts_grace_without_waiting_for_socket_close() -> Result<()> {
  let dir = tempfile::TempDir::new()?;
  let supervisor = Arc::new(Supervisor::new(SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  })?);
  let old = owned_resident(dir.path(), "w-released", "acp:old");
  let new = owned_resident(dir.path(), "w-current", "acp:new");
  supervisor.publish_worker(&old).await;
  supervisor.publish_worker(&new).await;
  let (connection, mut write, mut reader) = open_as(&supervisor, "acp:old").await;
  switch_client_id(&mut write, &mut reader, "acp:new").await;
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE.saturating_sub(Duration::from_secs(1))).await;
  assert!(supervisor.registry.get("w-released").await.is_some());
  tokio::time::advance(Duration::from_secs(2)).await;
  tokio::time::timeout(Duration::from_secs(5), async {
    while supervisor.registry.get("w-released").await.is_some() {
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  })
  .await?;
  assert!(supervisor.registry.get("w-current").await.is_some());
  drop(write);
  connection.await??;
  Ok(())
}

#[tokio::test]
async fn switching_client_id_on_a_live_connection_cleans_every_owned_worker() {
  let dir = tempfile::TempDir::new().unwrap();
  let supervisor = Arc::new(
    Supervisor::new(SupervisorOptions {
      socket_path: dir.path().join("daemon.sock"),
      agent_dir: dir.path().join("agent"),
    })
    .expect("supervisor"),
  );
  let old = owned_resident(dir.path(), "w-switch-old", "acp:old");
  let new = owned_resident(dir.path(), "w-switch-new", "acp:new");
  supervisor.publish_worker(&old).await;
  supervisor.publish_worker(&new).await;
  let (connection, mut write, mut reader) = open_as(&supervisor, "acp:old").await;
  switch_client_id(&mut write, &mut reader, "acp:new").await;
  drop(write);
  connection.await.expect("switched connection").unwrap();
  assert!(
    supervisor.registry.cleanup_armed(&old),
    "the superseded client id cleanup is armed"
  );
  assert!(
    supervisor.registry.cleanup_armed(&new),
    "the final client id cleanup is armed"
  );
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE + Duration::from_secs(1)).await;
  let stopped = tokio::time::timeout(Duration::from_secs(5), async {
    while supervisor.registry.get("w-switch-old").await.is_some()
      || supervisor.registry.get("w-switch-new").await.is_some()
    {
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  })
  .await;
  assert!(
    stopped.is_ok(),
    "switched client-owned workers were orphaned"
  );
}

#[tokio::test]
async fn another_live_connection_for_a_switched_away_client_keeps_its_owned_worker() {
  let dir = tempfile::TempDir::new().unwrap();
  let supervisor = Arc::new(
    Supervisor::new(SupervisorOptions {
      socket_path: dir.path().join("daemon.sock"),
      agent_dir: dir.path().join("agent"),
    })
    .expect("supervisor"),
  );
  let resident = owned_resident(dir.path(), "w-switch-holder", "acp:held");
  supervisor.publish_worker(&resident).await;
  let (switched, mut write, mut reader) = open_as(&supervisor, "acp:held").await;
  switch_client_id(&mut write, &mut reader, "acp:other").await;
  let (holder, holder_write) = connect_as(&supervisor, "acp:held").await;
  drop(write);
  switched.await.expect("switched connection").unwrap();
  assert!(
    !supervisor.registry.cleanup_armed(&resident),
    "the held client id keeps its owned worker"
  );
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE + Duration::from_secs(1)).await;
  for _ in 0..8 {
    tokio::task::yield_now().await;
  }
  assert!(
    supervisor.registry.get("w-switch-holder").await.is_some(),
    "another live connection holds the client id"
  );
  drop(holder_write);
  holder.await.expect("holder connection").unwrap();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE + Duration::from_secs(1)).await;
  let stopped = tokio::time::timeout(Duration::from_secs(5), async {
    while supervisor.registry.get("w-switch-holder").await.is_some() {
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  })
  .await;
  assert!(
    stopped.is_ok(),
    "the last connection closing stops the owned worker"
  );
}

fn owned_resident(dir: &std::path::Path, worker_id: &str, owner: &str) -> Arc<ResidentWorker> {
  let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
      "version": 2,
      "workerId": worker_id,
      "pid": 0,
      "socketPath": "/tmp/none.sock",
      "recoveryJournalPath": "/tmp/none.jsonl",
      "supervisorSocketPath": "/tmp/none.sock",
      "authenticationToken": "token",
      "rootActiveSessionId": worker_id,
      "ownerClientId": owner,
      "createdAt": "t",
      "updatedAt": "t",
      "lifecycle": "ready",
      "createCommand": {},
      "consecutiveFailures": 0,
  }))
  .expect("descriptor");
  ResidentWorker::new(
    worker_id.to_string(),
    descriptor,
    dir.join(format!("{worker_id}.json")),
  )
}

/// Reconnecting while an expired timer waits on the descriptor must
/// prevent a stop. The first connectivity check already happened when
/// the slot clears, but the descriptor read can yield to a new client.
#[tokio::test]
async fn reconnect_during_expired_cleanup_keeps_owned_worker() {
  let dir = tempfile::TempDir::new().unwrap();
  let supervisor = Arc::new(
    Supervisor::new(SupervisorOptions {
      socket_path: dir.path().join("daemon.sock"),
      agent_dir: dir.path().join("agent"),
    })
    .expect("supervisor"),
  );
  let resident = owned_resident(dir.path(), "w-reconnect", "acp:reconnect");
  supervisor.publish_worker(&resident).await;
  let (first, first_write) = connect_as(&supervisor, "acp:reconnect").await;
  drop(first_write);
  first.await.expect("first connection").unwrap();
  assert!(supervisor.registry.cleanup_armed(&resident));

  let guard = resident.descriptor.lock().await;
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE + Duration::from_secs(1)).await;
  for _ in 0..8 {
    tokio::task::yield_now().await;
  }
  assert!(
    !supervisor.registry.cleanup_armed(&resident),
    "timer expired"
  );
  let (reconnected, reconnected_write) = connect_as(&supervisor, "acp:reconnect").await;
  drop(guard);
  for _ in 0..8 {
    tokio::task::yield_now().await;
  }
  assert!(
    supervisor.registry.get("w-reconnect").await.is_some(),
    "reconnected owner keeps worker even when old timer expired"
  );
  assert!(
    resident.descriptor.lock().await.stop_requested_at.is_none(),
    "reconnect must veto the stop tombstone"
  );
  drop(reconnected_write);
  reconnected.await.expect("reconnected connection").unwrap();
}

/// A client-owned worker stops 30 seconds after its owner's LAST
/// connection closes (the TS `scheduleOwnedWorkerCleanup` port): a
/// second connection of the same client id (one process, several
/// connections) keeps the worker, an owner that reconnects inside
/// the grace keeps it, and the stop waits out the full grace instead
/// of firing at the disconnect.
#[tokio::test]
async fn a_client_owned_worker_stops_after_its_owner_s_last_connection_closes() {
  let dir = tempfile::TempDir::new().unwrap();
  let supervisor = Arc::new(
    Supervisor::new(SupervisorOptions {
      socket_path: dir.path().join("daemon.sock"),
      agent_dir: dir.path().join("agent"),
    })
    .expect("supervisor"),
  );
  let resident = owned_resident(dir.path(), "w-owned", "acp:1");
  supervisor.publish_worker(&resident).await;

  // Phase 1: two connections speak for acp:1; closing one must leave
  // the worker alone while the other still holds the id.
  let (a, a_write) = connect_as(&supervisor, "acp:1").await;
  let (b, b_write) = connect_as(&supervisor, "acp:1").await;
  drop(a_write);
  a.await.expect("connection a's task").unwrap();
  // Phase 2: the last connection closes -> the grace timer is armed.
  drop(b_write);
  b.await.expect("connection b's task").unwrap();
  // Phase 3: the owner reconnects well inside the grace.
  let (c, c_write) = connect_as(&supervisor, "acp:1").await;
  // Phase 4: the timer expires with the reconnected owner live, so
  // it must leave the worker alone.
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE + Duration::from_secs(1)).await;
  for _ in 0..8 {
    tokio::task::yield_now().await;
  }
  assert!(
    !supervisor.registry.cleanup_armed(&resident),
    "the expiry ran"
  );
  assert!(
    supervisor.registry.get("w-owned").await.is_some(),
    "the reconnecting owner keeps its worker"
  );
  drop(c_write);
  c.await.expect("connection c's task").unwrap();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE.saturating_sub(Duration::from_secs(1))).await;
  for _ in 0..8 {
    tokio::task::yield_now().await;
  }
  assert!(
    supervisor.registry.get("w-owned").await.is_some(),
    "the worker keeps running inside the grace"
  );
  tokio::time::advance(Duration::from_secs(2)).await;
  let stopped = tokio::time::timeout(Duration::from_secs(5), async {
    while supervisor.registry.get("w-owned").await.is_some() {
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  })
  .await;
  assert!(stopped.is_ok(), "the owned worker was never stopped");
}

#[tokio::test]
async fn roster_snapshot_handoff_keeps_newer_rows_and_rejects_queued_stale_pushes() {
  use crate::observation::supervisor_roster_seed::tests::{
    drain_roster_pushes, live_child_summary, roster_fixture, roster_row_for_child,
  };
  let (dir, supervisor, root, child) = roster_fixture().await;
  let mut events = supervisor.events.subscribe();
  let mut summary = live_child_summary(&root, &child);
  supervisor.write_roster_summary(&summary, Some("w-old"));
  let old_push = drain_roster_pushes(&mut events).pop().expect("old push");
  let old_row = roster_row_for_child(&supervisor, "sub-9");
  let response = supervisor
    .handle_roster_subscribe("sub", "roster_subscribe")
    .await;
  let mut response = response_line(&response);

  // Both frames predate the final response write. The deletion must not
  // remove the replacement, nor may the old addition restore its old fields.
  supervisor.roster.lock().unwrap().delete(&old_row.agent_id);
  supervisor.push_roster_update(Vec::new(), vec![old_row.agent_id.clone()]);
  let old_removal = drain_roster_pushes(&mut events).pop().expect("old removal");
  summary["cwd"] = json!("/newer/live/cwd");
  summary["model"] = json!({ "provider": "new", "modelId": "new-model" });
  supervisor.write_roster_summary(&summary, Some("w-new"));
  let new_push = drain_roster_pushes(&mut events).pop().expect("new push");

  let mut subscribed = false;
  supervisor.prepare_roster_response(&mut response, &mut subscribed);
  assert!(subscribed);
  assert_eq!(
    response["data"]["roster"][0]["summary"]["cwd"],
    "/newer/live/cwd"
  );
  assert_eq!(response["data"]["roster"][0]["workerId"], "w-new");
  assert!(supervisor.current_roster_push(&old_push).is_none());
  assert!(supervisor.current_roster_push(&old_removal).is_none());
  assert_eq!(
    supervisor.current_roster_push(&new_push).as_deref(),
    Some(&new_push)
  );
  for changed in [
    vec![
      old_push["changed"][0].clone(),
      new_push["changed"][0].clone(),
    ],
    vec![
      new_push["changed"][0].clone(),
      old_push["changed"][0].clone(),
    ],
  ] {
    let mixed = json!({
      "type": "roster_update",
      "changed": changed,
      "removed": [old_row.agent_id.as_str(), "already-deleted"],
    });
    let filtered = supervisor
      .current_roster_push(&mixed)
      .expect("current row survives");
    assert_eq!(filtered["changed"], new_push["changed"]);
    assert_eq!(filtered["removed"], json!(["already-deleted"]));
  }

  // A deletion after snapshot capture remains deliverable, and its queued
  // predecessor cannot resurrect the now-missing row.
  supervisor.roster.lock().unwrap().delete(&old_row.agent_id);
  supervisor.push_roster_update(Vec::new(), vec![old_row.agent_id]);
  let deletion = drain_roster_pushes(&mut events)
    .pop()
    .expect("new deletion");
  assert_eq!(
    supervisor.current_roster_push(&deletion).as_deref(),
    Some(&deletion)
  );
  assert!(supervisor.current_roster_push(&new_push).is_none());
  let mut unsubscribe = response_line(&Supervisor::handle_roster_unsubscribe(
    "unsub",
    "roster_unsubscribe",
  ));
  supervisor.prepare_roster_response(&mut unsubscribe, &mut subscribed);
  assert!(!subscribed);
  std::fs::remove_dir_all(dir).expect("remove fixture");
}

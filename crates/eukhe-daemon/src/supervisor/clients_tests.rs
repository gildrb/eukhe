use super::*;
use crate::supervisor::SupervisorOptions;
use eukhe_types::daemon::DaemonWorkerDescriptor;
use eukhe_types::platform::transport::TransportStream;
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
  let capacity = crate::backpressure::EVENT_RING_CAPACITY;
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

async fn connect_as(
  supervisor: &Arc<Supervisor>,
  client_id: &str,
) -> (
  tokio::task::JoinHandle<Result<()>>,
  tokio::net::unix::OwnedWriteHalf,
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
  (connection, client_write)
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
  supervisor.registry.insert(Arc::clone(&resident)).await;
  let (first, first_write) = connect_as(&supervisor, "acp:reconnect").await;
  drop(first_write);
  first.await.expect("first connection").unwrap();
  assert!(resident.owner_cleanup.lock().unwrap().is_some());

  // Hold the descriptor AFTER arming, while the expired timer passes
  // its first client_connected check and waits to read ownership.
  let guard = resident.descriptor.lock().await;
  tokio::time::pause();
  tokio::time::advance(OWNED_WORKER_DISCONNECT_GRACE + Duration::from_secs(1)).await;
  for _ in 0..8 {
    tokio::task::yield_now().await;
  }
  assert!(
    resident.owner_cleanup.lock().unwrap().is_none(),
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
  supervisor.registry.insert(Arc::clone(&resident)).await;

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
    resident.owner_cleanup.lock().unwrap().is_none(),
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
  use crate::supervisor_roster_seed::tests::{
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

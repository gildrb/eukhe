use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eukhe_platform::transport::TransportStream;
use serde_json::{json, Value};

use super::{OutboundType, Worker};
use crate::journal::WorkerRecoveryJournal;
use crate::worker::WorkerConfig;
use eukhe_platform::framing::{write_frame, PrivateFrameReader};
use eukhe_types::daemon::framing::DEFAULT_PRIVATE_FRAME_LIMITS;

const DEADLINE: Duration = Duration::from_secs(20);

#[test]
fn queued_frames_route_by_envelope_even_when_the_payload_names_another_session() {
  use super::{DaemonOutbound, OutboundFrame};
  use crate::protocol::DaemonSessionClosedReason;

  let closed = OutboundFrame::encode(DaemonOutbound::SessionClosed {
    active_session_id: "before".into(),
    reason: DaemonSessionClosedReason::Killed,
    meta: None,
    rest: serde_json::Map::default(),
  })
  .expect("close broadcast");
  let question = OutboundFrame::encode(DaemonOutbound::SideQuestionEvent {
    active_session_id: "after".into(),
    event: json!({"activeSessionId":"before"}),
    rest: serde_json::Map::default(),
  })
  .expect("side question");
  assert_eq!(closed.outbound_type, OutboundType::SessionEvent);
  assert_eq!(question.outbound_type, OutboundType::SideQuestionEvent);
  for (id, frame) in [("before", closed), ("after", question)] {
    let payload: Value = serde_json::from_slice(&frame.payload).expect("wire event");
    assert_eq!(frame.active_session_id, id);
    assert_eq!(payload["activeSessionId"], id);
  }
}

fn worker(dir: &Path, script: Value) -> Arc<Worker> {
  std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
  std::fs::create_dir_all(dir.join("work")).expect("cwd");
  let config = WorkerConfig {
    socket_path: dir.join("worker.sock"),
    supervisor_socket_path: PathBuf::new(),
    token: "token".to_owned(),
    worker_instance_id: String::new(),
    active_session_id: "worker-test".to_owned(),
    agent_dir: dir.join("agent"),
    recovery_journal_path: dir.join("recovery.jsonl"),
    script: Some(script),
  };
  let worker = Worker::new(config, None);
  *worker.recovery.lock().unwrap() =
    Some(WorkerRecoveryJournal::open(&dir.join("recovery.jsonl")).expect("journal"));
  Arc::new(worker)
}

async fn create(worker: &Worker, payload: Value) {
  let response = worker.dispatch("create", &payload).await;
  assert!(response.success, "create failed: {response:?}");
}

const MEMORY_SESSION_ID: &str = "0192a000-0000-7000-8000-00000000c0de";

async fn memory_worker(dir: &Path) -> Arc<Worker> {
  memory_worker_with_role(dir, true).await
}

async fn memory_root_worker(dir: &Path) -> Arc<Worker> {
  memory_worker_with_role(dir, false).await
}

async fn memory_worker_with_role(dir: &Path, worker_role: bool) -> Arc<Worker> {
  let worker = worker(
    dir,
    json!({"modelId": "faux-1", "chatMemory": true, "responses": ["ack"]}),
  );
  let mut payload = json!({
    "cwd": dir,
    "sessionDir": dir.join("sessions"),
    "sessionId": MEMORY_SESSION_ID
  });
  if worker_role {
    payload["rlmDepth"] = json!(1);
    payload["rlmMaxDepth"] = json!(3);
    payload["parentSessionPath"] = json!(dir.join("main-session"));
    payload["runtimeMetadata"] = json!({
      "kind": "subagent",
      "rlmChildId": "sub-0000c0de",
      "parentActiveSessionId": "main-live",
      "rlmDepth": 1,
      "worker": true
    });
  }
  create(&worker, payload).await;
  worker
}

fn memory_chat(worker: &Worker) -> PathBuf {
  let mut chats = std::fs::read_dir(worker.config.agent_dir.join("chat/sessions")).unwrap();
  let chat = chats.next().expect("opened session chat").unwrap().path();
  assert!(chats.next().is_none(), "only the active chat was opened");
  chat
}

async fn assert_memory_owner(chat: PathBuf, agent_dir: &Path) {
  let memory = tokio::time::timeout(
    DEADLINE,
    eukhe_core::session::memory::Memory::open(
      chat,
      Arc::new(eukhe_core::session::memory::SettingsSummarizer::in_process(
        agent_dir.to_path_buf(),
      )),
    ),
  )
  .await
  .expect("old chat owner released")
  .expect("reopen old chat");
  memory.status().await.expect("old chat becomes reachable");
  assert!(memory.owns().await);
}

async fn send(
  stream: &mut tokio::net::unix::OwnedWriteHalf,
  command: &str,
  id: &str,
  payload: Value,
) {
  write_frame(
    stream,
    &json!({ "kind": "command", "requestId": id, "commandType": command }),
    &serde_json::to_vec(&payload).expect("payload"),
    DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .await
  .expect("send command");
}

async fn read(stream: &mut PrivateFrameReader<tokio::net::unix::OwnedReadHalf>) -> Value {
  let frame = tokio::time::timeout(DEADLINE, stream.read_frame())
    .await
    .expect("response within deadline")
    .expect("connection remains open")
    .expect("response frame");
  serde_json::from_slice(&frame.payload).expect("response JSON")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disconnect_releases_socket_but_held_prompt_completes() {
  let dir = tempfile::tempdir().expect("tempdir");
  let gate = dir.path().join("gate.sock");
  let gate_listener = tokio::net::UnixListener::bind(&gate).expect("bind gate");
  let worker = worker(
    dir.path(),
    json!({"responses": [{"text": "released", "holdUntilReleased": gate}]}),
  );
  create(
    &worker,
    json!({"noSession": true, "cwd": dir.path().join("work")}),
  )
  .await;
  let (server, client) = tokio::net::UnixStream::pair().expect("socket pair");
  let mut events = worker.events.subscribe();
  let connection = {
    let worker = Arc::clone(&worker);
    let stream: Box<dyn TransportStream> = Box::new(server);
    tokio::spawn(async move { worker.handle_connection(stream).await })
  };
  let (reader, mut writer) = client.into_split();
  let mut reader = PrivateFrameReader::new(reader, DEFAULT_PRIVATE_FRAME_LIMITS);
  send(
    &mut writer,
    "worker_auth",
    "auth",
    json!({
      "token": "token",
      "supervisorGeneration": "test",
      "supervisorPid": std::process::id(),
      "supervisorSocketPath": dir.path().join("supervisor.sock")
    }),
  )
  .await;
  let _hello = read(&mut reader).await;
  assert!(read(&mut reader).await["success"]
    .as_bool()
    .unwrap_or(false));
  send(
    &mut writer,
    "prompt_and_wait",
    "prompt",
    json!({"message": "held"}),
  )
  .await;
  let (held, _) = tokio::time::timeout(DEADLINE, gate_listener.accept())
    .await
    .expect("prompt reaches hold gate")
    .expect("accept held request");
  drop(writer);
  loop {
    let frame = tokio::time::timeout(DEADLINE, reader.read_frame())
      .await
      .expect("socket EOF deadline")
      .expect("socket frame read");
    if frame.is_none() {
      break;
    }
  }
  tokio::time::timeout(DEADLINE, connection)
    .await
    .expect("connection loop exits on EOF")
    .expect("connection task")
    .expect("connection result");
  drop(held);
  loop {
    let frame = tokio::time::timeout(DEADLINE, events.recv())
      .await
      .expect("agent_end deadline")
      .expect("event pump");
    if frame.outbound_type == OutboundType::SessionEvent {
      let payload: Value = serde_json::from_slice(&frame.payload).expect("session event JSON");
      if payload["event"]["type"] == "agent_end" {
        break;
      }
    }
  }
  let messages = worker.dispatch("get_messages", &json!({})).await;
  assert!(messages.success, "get_messages: {messages:?}");
  assert_eq!(
    messages.data.expect("messages")["messages"]
      .as_array()
      .expect("message array")
      .last()
      .expect("assistant message")["role"],
    "assistant"
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_a_peer_while_its_pause_is_in_flight_drains_only_its_own_lease() {
  let (_dir, worker) =
    crate::durable_test_support::created_worker("peer-pauses", json!(["ack"])).await;
  let other = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({"clientId":"other", "leaseKey":"k"}),
    )
    .await;
  let other_id = other.data.expect("second lease")["pauseId"].clone();
  let mut peer = super::SessionAttachGuard {
    worker: Arc::clone(&worker),
    token: "peer".to_owned(),
    pause_command: None,
  };
  let (resume, wait) = tokio::sync::oneshot::channel();
  let (paused, acquired) = tokio::sync::oneshot::channel();
  let session = Arc::clone(&worker);
  peer.dispatch_pause(async move {
    wait.await.expect("disconnect before acquire");
    let response = session
      .dispatch(
        "acquire_session_input_pause",
        &json!({"clientId":"peer", "leaseKey":"k"}),
      )
      .await;
    assert!(response.success, "{response:?}");
    paused.send(()).expect("peer acquired");
  });
  drop(peer);
  let parked = worker
    .dispatch("follow_up", &json!({"message":"once"}))
    .await;
  assert!(parked.success, "{parked:?}");
  assert_eq!(
    crate::durable_test_support::worker_rows(&worker, "pi.user").await,
    [] as [serde_json::Value; 0]
  );
  let mut events = worker.events.subscribe();
  resume.send(()).expect("finish pending peer command");
  acquired.await.expect("peer acquired after drop");
  let released = worker
    .dispatch(
      "release_session_input_pause",
      &json!({
        "clientId":"other", "pauseId":other_id
      }),
    )
    .await;
  assert!(released.success, "{released:?}");
  tokio::time::timeout(DEADLINE, async {
    loop {
      let frame = events.recv().await.expect("event pump");
      if frame.outbound_type == OutboundType::SessionEvent {
        let payload: Value = serde_json::from_slice(&frame.payload).expect("event");
        if payload["event"]["type"] == "agent_end" {
          break;
        }
      }
    }
  })
  .await
  .expect("peer release resumes the parked input");
  let rows = crate::durable_test_support::worker_rows(&worker, "pi.user").await;
  assert_eq!(rows.len(), 1);
  assert!(rows[0].to_string().contains("once"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pinned_attachments_check_the_full_identity_and_release_independently() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = memory_root_worker(dir.path()).await;
  let mut params = json!({
    "clientId": "gateway", "clientKind": "gateway", "supervisorConnectionToken": "shared",
    "expectedSessionId": MEMORY_SESSION_ID,
    "expectedSessionFile": dir.path().join("elsewhere").join(MEMORY_SESSION_ID),
  });
  let wrong_file = worker.dispatch("attach", &params).await;
  assert!(
    !wrong_file.success,
    "same id but another file: {wrong_file:?}"
  );
  params["expectedSessionFile"] = json!(dir.path().join("sessions").join(MEMORY_SESSION_ID));
  params["expectedSessionId"] = json!("another-session");
  let wrong_id = worker.dispatch("attach", &params).await;
  assert!(!wrong_id.success, "same path but another id: {wrong_id:?}");
  params["expectedSessionId"] = json!(MEMORY_SESSION_ID);
  let gateway = worker.dispatch("attach", &params).await;
  assert!(gateway.success, "{gateway:?}");
  params["clientId"] = json!("editor");
  params["clientKind"] = json!("interactive");
  let editor = worker.dispatch("attach", &params).await;
  assert!(editor.success, "{editor:?}");
  let detached = worker.dispatch("detach", &params).await;
  assert!(detached.success, "{detached:?}");
  let stale_prompt = worker
    .dispatch(
      "prompt",
      &json!({ "message": "stale", "clientId": "editor", "requirePinnedSession": true }),
    )
    .await;
  assert!(
    !stale_prompt.success,
    "a different client still holds the pin"
  );
  let blocked = worker.dispatch("new_session", &json!({})).await;
  assert!(!blocked.success, "the gateway still owns its attachment");
  assert_eq!(
    worker.ready_session().unwrap().session_id(),
    MEMORY_SESSION_ID
  );
  worker.release_session_attachments("shared", true);
  let replaced = worker.dispatch("new_session", &json!({})).await;
  assert!(replaced.success, "connection loss must unpin: {replaced:?}");
  assert_ne!(
    worker.ready_session().unwrap().session_id(),
    MEMORY_SESSION_ID
  );
  params["message"] = json!("for the old root");
  let misdirected = worker.dispatch("prompt", &params).await;
  assert!(
    !misdirected.success,
    "a stale root must not receive the prompt"
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replacing_memory_session_releases_old_session_and_chat_owner() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = memory_worker(dir.path()).await;
  let old_chat = memory_chat(&worker);
  let old_hosted_strong = worker.session.get().expect("old hosted session");
  let old_deps = Arc::downgrade(old_hosted_strong.deps());
  let old_session = Arc::downgrade(&old_hosted_strong.session().expect("old session"));
  let old_hosted = Arc::downgrade(&old_hosted_strong);
  drop(old_hosted_strong);
  let old_memory = worker
    .session
    .get()
    .and_then(|hosted| hosted.deps().memory.clone())
    .expect("old session memory");
  assert!(old_memory.owns().await);
  drop(old_memory);

  let replaced = worker.dispatch("new_session", &json!({})).await;
  assert!(replaced.success, "new_session failed: {replaced:?}");
  assert!(old_hosted.upgrade().is_none(), "replaced session retained");
  assert!(
    old_deps.upgrade().is_none(),
    "replaced dependencies retained"
  );
  assert!(old_session.upgrade().is_none(), "replaced session retained");
  assert_memory_owner(old_chat, &worker.config.agent_dir).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_session_reopen_releases_old_session_and_keeps_one_memory_owner() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = memory_root_worker(dir.path()).await;
  let state = worker.dispatch("get_state", &json!({})).await;
  assert!(state.success, "get_state failed: {state:?}");
  let state = state.data.expect("state");
  let session_path = state["sessionFile"]
    .as_str()
    .expect("session file")
    .to_owned();
  let old_hosted_strong = worker.session.get().expect("old hosted session");
  let old_memory = old_hosted_strong.deps().memory.clone().expect("bound chat");
  assert!(old_memory.owns().await);
  let old_deps = Arc::downgrade(old_hosted_strong.deps());
  let old_session = Arc::downgrade(&old_hosted_strong.session().expect("old session"));
  let old_hosted = Arc::downgrade(&old_hosted_strong);
  drop(old_hosted_strong);

  let reopened = worker
    .dispatch("switch_session", &json!({ "sessionPath": session_path }))
    .await;
  assert!(reopened.success, "same-session reopen failed: {reopened:?}");
  assert!(
    !old_memory.owns().await,
    "closed session retained chat ownership"
  );
  assert!(
    old_memory.status().await.is_err(),
    "retired chat remained usable"
  );
  assert!(
    old_hosted.upgrade().is_none(),
    "old hosted session retained"
  );
  assert!(old_deps.upgrade().is_none(), "old dependencies retained");
  assert!(old_session.upgrade().is_none(), "old session retained");
  let current = worker.session.get().expect("reopened hosted session");
  assert_eq!(current.session_id(), MEMORY_SESSION_ID);
  let memory = current.deps().memory.as_ref().expect("reopened memory");
  assert!(
    memory.owns().await,
    "reopened chat is not owned before requests"
  );
  memory
    .status()
    .await
    .expect("reopened chat becomes reachable");
  assert!(memory.owns().await, "reopened chat is not owned");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_releases_session_and_chat_owner() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = memory_worker(dir.path()).await;
  let old_chat = memory_chat(&worker);
  let old_hosted_strong = worker.session.get().expect("old hosted session");
  let old_deps = Arc::downgrade(old_hosted_strong.deps());
  let old_session = Arc::downgrade(&old_hosted_strong.session().expect("old session"));
  let old_hosted = Arc::downgrade(&old_hosted_strong);
  drop(old_hosted_strong);

  let closed = worker.dispatch("shutdown", &json!({})).await;
  assert!(closed.success, "shutdown failed: {closed:?}");
  assert!(worker.session.get().is_none(), "session slot retained");
  assert!(
    old_hosted.upgrade().is_none(),
    "closed hosted session retained"
  );
  assert!(old_deps.upgrade().is_none(), "closed dependencies retained");
  assert!(old_session.upgrade().is_none(), "closed session retained");
  assert_memory_owner(old_chat, &worker.config.agent_dir).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_session_identity_cannot_remove_replacement() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = worker(dir.path(), json!({"responses": ["ok"]}));
  create(
    &worker,
    json!({"cwd": dir.path().join("work"), "sessionDir": dir.path().join("sessions")}),
  )
  .await;
  let old = worker.session.get().expect("old hosted session");
  let replaced = worker.dispatch("new_session", &json!({})).await;
  assert!(replaced.success, "new_session failed: {replaced:?}");
  let current = worker.session.get().expect("replacement hosted session");
  assert!(
    worker.session.take_if(&old).is_none(),
    "stale identity removed the replacement"
  );
  assert!(Arc::ptr_eq(
    &worker.session.get().expect("replacement retained"),
    &current
  ));
}

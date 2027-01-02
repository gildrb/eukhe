use super::create::client_herdr_config;
use super::{
  anyhow, broadcast, create_daemon_replay_info, current_protocol_info, default_client_capabilities,
  json, normalize_client_capabilities, peer_command_allowed, response_failure, response_success,
  worker_peer_command_allowed, write_frame, write_frame_segments, Arc, AtomicU64, ConnectionRole,
  Context, DaemonOutbound, DaemonResponse, DaemonResumeCursor, Map, Ordering, Result,
  TransportStream, Value, Worker, WorkerRecoveryJournal, DAEMON_APP_VERSION, DAEMON_SCHEMA_ID,
  DAEMON_SCHEMA_REVISION, DEFAULT_PRIVATE_FRAME_LIMITS, PEER_COMMAND_NOT_ALLOWED,
};
use std::collections::HashMap;
use std::future::Future;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::types::{InputSubmission, ScanOrder, SubmissionQuery, SubmissionState};
use eukhe_platform::framing::PrivateFrameReader;
use eukhe_types::daemon::framing::PrivateFrame;
use eukhe_types::daemon::{DaemonClientKind, DaemonWorkerCommand};
use serde::Deserialize as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthOutcome {
  Authenticated,
  Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopCommand {
  WorkerAuth,
  PeerAuth,
  RegisterPeerTransport,
  Ping,
  Shutdown,
  Handover,
  CancelRequest,
  Watch,
  Attach,
  Detach,
  Dispatched,
}

impl LoopCommand {
  fn parse(command_type: &str) -> Self {
    match command_type {
      "worker_auth" => Self::WorkerAuth,
      "peer_auth" => Self::PeerAuth,
      "worker_register_peer_transport" => Self::RegisterPeerTransport,
      "worker_ping" => Self::Ping,
      "shutdown" => Self::Shutdown,
      "worker_handover" => Self::Handover,
      "cancel_request" => Self::CancelRequest,
      "wait_for_idle" | "wait_for_headless_completion" => Self::Watch,
      "attach" => Self::Attach,
      "detach" => Self::Detach,
      _ => Self::Dispatched,
    }
  }
}

pub(crate) enum WorkerAnswer {
  Typed(DaemonResponse),
  Attached {
    active_session_id: String,
    line: Vec<u8>,
  },
}

impl WorkerAnswer {
  fn success(&self) -> bool {
    match self {
      WorkerAnswer::Typed(response) => response.success,
      WorkerAnswer::Attached { .. } => true,
    }
  }
}

impl From<DaemonResponse> for WorkerAnswer {
  fn from(response: DaemonResponse) -> Self {
    WorkerAnswer::Typed(response)
  }
}

fn payload_client_id(payload: &Value) -> String {
  payload
    .get("clientId")
    .and_then(Value::as_str)
    .unwrap_or("anonymous")
    .to_string()
}

fn payload_strings(payload: &Value, key: &str) -> Option<Vec<String>> {
  payload.get(key).and_then(Value::as_array).map(|array| {
    array
      .iter()
      .filter_map(Value::as_str)
      .map(str::to_string)
      .collect()
  })
}

#[derive(Debug, Clone, Copy)]
enum ImagePayloads {
  Kept,
  Elided,
}

impl ImagePayloads {
  fn applied(self, mut row: Value) -> Value {
    match self {
      ImagePayloads::Kept => row,
      ImagePayloads::Elided => {
        crate::snapshot_stream::elide_snapshot_image_payloads(std::slice::from_mut(&mut row));
        row
      }
    }
  }
}

struct AttachTranscript {
  entries: Vec<Arc<eukhe_durable::types::EntryRecord>>,
  partial: Option<eukhe_types::pi_ai::AssistantMessage>,
  images: ImagePayloads,
}

impl serde::Serialize for AttachTranscript {
  fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    let partial = self
      .partial
      .as_ref()
      .and_then(super::durable_host::wire_messages::assistant_wire_message)
      .and_then(|partial| serde_json::to_value(partial).ok());
    serializer.collect_seq(
      crate::commands::state_getters::mirror_context_rows(&self.entries)
        .chain(partial)
        .map(|row| self.images.applied(row)),
    )
  }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AttachResult<'a> {
  protocol: Value,
  active_session_id: &'a str,
  #[serde(skip_serializing_if = "Option::is_none")]
  state: Option<&'a Value>,
  #[serde(skip_serializing_if = "Option::is_none")]
  messages: Option<&'a AttachTranscript>,
  snapshot: AttachSnapshot<'a>,
  replay: Value,
  last_event_sequence: u64,
  last_event_cursor: &'a Value,
  client: Value,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AttachSnapshot<'a> {
  active_session_id: &'a str,
  summary: &'a Value,
  state: &'a Value,
  messages: &'a AttachTranscript,
  last_event_sequence: u64,
  last_event_cursor: &'a Value,
  children: &'a [Value],
}

pub(crate) struct OutboundFrame {
  pub(crate) payload: Vec<u8>,
  active_session_id: String,
  pub(crate) outbound_type: OutboundType,
  pub(crate) seq: u64,
}

impl OutboundFrame {
  pub(crate) fn new(
    payload: Vec<u8>,
    outbound_type: OutboundType,
    active_session_id: String,
  ) -> Self {
    OutboundFrame {
      payload,
      active_session_id,
      outbound_type,
      seq: 0,
    }
  }

  pub(crate) fn encode(outbound: DaemonOutbound) -> Result<Self> {
    let payload = serde_json::to_vec(&outbound)?;
    let (kind, id) = match outbound {
      DaemonOutbound::SessionEvent {
        active_session_id, ..
      }
      | DaemonOutbound::SessionClosed {
        active_session_id, ..
      }
      | DaemonOutbound::SessionReplaced {
        active_session_id, ..
      } => (OutboundType::SessionEvent, active_session_id),
      DaemonOutbound::SideQuestionEvent {
        active_session_id, ..
      } => (OutboundType::SideQuestionEvent, active_session_id),
      DaemonOutbound::EditorPermission {
        active_session_id, ..
      } => (OutboundType::EditorPermission, active_session_id),
      DaemonOutbound::StateTreeUpdate {
        active_session_id, ..
      } => (OutboundType::StateTreeUpdate, active_session_id),
      DaemonOutbound::Response { .. }
      | DaemonOutbound::SessionListProgress { .. }
      | DaemonOutbound::SessionListItem { .. }
      | DaemonOutbound::DaemonHello { .. }
      | DaemonOutbound::DaemonClosing { .. }
      | DaemonOutbound::HeartbeatsChanged { .. }
      | DaemonOutbound::RosterUpdate { .. }
      | DaemonOutbound::SessionResynced { .. }
      | DaemonOutbound::SessionAttached { .. }
      | DaemonOutbound::SessionSnapshotBegin { .. }
      | DaemonOutbound::SessionSnapshotChunk { .. }
      | DaemonOutbound::SessionSnapshotEnd { .. }
      | DaemonOutbound::SessionSnapshotFailed { .. }
      | DaemonOutbound::SessionDetached { .. }
      | DaemonOutbound::SessionBinding { .. } => {
        return Err(anyhow!("not a worker session broadcast"));
      }
    };
    Ok(Self::new(payload, kind, id))
  }

  pub(crate) fn heartbeats_changed() -> Self {
    Self::new(
      br#"{"type":"heartbeats_changed"}"#.to_vec(),
      OutboundType::HeartbeatsChanged,
      String::new(),
    )
  }

  pub(crate) fn cron_changed() -> Self {
    Self::new(
      br#"{"type":"cron_changed"}"#.to_vec(),
      OutboundType::CronChanged,
      String::new(),
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutboundType {
  Response,
  SessionEvent,
  SideQuestionEvent,
  EditorPermission,
  StateTreeUpdate,
  HeartbeatsChanged,
  CronChanged,
}

impl OutboundType {
  /// Every outbound type and its wire name: one table for both directions.
  const NAMED: [(Self, &'static str); 7] = [
    (Self::Response, "response"),
    (Self::SessionEvent, "session_event"),
    (Self::SideQuestionEvent, "side_question_event"),
    (Self::EditorPermission, "editor_permission"),
    (Self::StateTreeUpdate, "state_tree_update"),
    (Self::HeartbeatsChanged, "heartbeats_changed"),
    (Self::CronChanged, "cron_changed"),
  ];

  pub(crate) fn as_str(self) -> &'static str {
    Self::NAMED
      .iter()
      .find_map(|(kind, name)| (*kind == self).then_some(*name))
      .expect("every outbound type is named")
  }

  pub(crate) fn parse(outbound_type: &str) -> Option<Self> {
    Self::NAMED
      .iter()
      .find_map(|(kind, name)| (*name == outbound_type).then_some(*kind))
  }
}

pub(crate) struct EventPump {
  events: broadcast::Sender<Arc<OutboundFrame>>,
  next_seq: AtomicU64,
  send_guard: std::sync::Mutex<()>,
  sinks: std::sync::Mutex<Vec<std::sync::Weak<ConnectionSink>>>,
}

impl EventPump {
  pub(crate) fn new() -> Self {
    let (events, _) = broadcast::channel(4096);
    EventPump {
      events,
      next_seq: AtomicU64::new(0),
      send_guard: std::sync::Mutex::new(()),
      sinks: std::sync::Mutex::new(Vec::new()),
    }
  }

  pub(crate) fn subscribe(&self) -> broadcast::Receiver<Arc<OutboundFrame>> {
    self.events.subscribe()
  }

  pub(crate) fn register(&self, sink: &Arc<ConnectionSink>) {
    let mut sinks = self
      .sinks
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    sinks.retain(|registered| registered.strong_count() > 0);
    sinks.push(Arc::downgrade(sink));
  }

  pub(crate) async fn delivered(&self, gate: u64) {
    let sinks: Vec<Arc<ConnectionSink>> = self
      .sinks
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .iter()
      .filter_map(std::sync::Weak::upgrade)
      .collect();
    for sink in sinks {
      sink.wait_flushed(gate).await;
    }
  }

  pub(crate) fn send(&self, mut frame: OutboundFrame) {
    let _guard = self.send_guard.lock().unwrap();
    frame.seq = self.next_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = self.events.send(Arc::new(frame));
  }

  pub(crate) fn current_seq(&self) -> u64 {
    self.next_seq.load(Ordering::SeqCst)
  }
}

pub(crate) struct ConnectionSink {
  pub(crate) writer: Arc<tokio::sync::Mutex<Box<dyn eukhe_platform::transport::AsyncWriteHalf>>>,
  flushed: tokio::sync::watch::Sender<u64>,
  _flushed_anchor: tokio::sync::watch::Receiver<u64>,
  entry_seq: u64,
  closed: tokio::sync::watch::Sender<bool>,
  _closed_anchor: tokio::sync::watch::Receiver<bool>,
}

const FLUSH_CLOSED: u64 = u64::MAX;

impl ConnectionSink {
  pub(crate) fn new(
    writer: Arc<tokio::sync::Mutex<Box<dyn eukhe_platform::transport::AsyncWriteHalf>>>,
    entry_seq: u64,
  ) -> Self {
    let (flushed, flushed_anchor) = tokio::sync::watch::channel(0);
    let (closed, closed_anchor) = tokio::sync::watch::channel(false);
    ConnectionSink {
      writer,
      flushed,
      _flushed_anchor: flushed_anchor,
      entry_seq,
      closed,
      _closed_anchor: closed_anchor,
    }
  }

  pub(crate) fn mark_flushed(&self, seq: u64) {
    let _ = self.flushed.send(seq);
  }

  pub(crate) fn mark_closed(&self) {
    let _ = self.flushed.send(FLUSH_CLOSED);
    let _ = self.closed.send(true);
  }

  pub(crate) async fn closed(&self) {
    let mut closed = self.closed.subscribe();
    if *closed.borrow_and_update() {
      return;
    }
    while closed.changed().await.is_ok() {
      if *closed.borrow_and_update() {
        return;
      }
    }
  }

  pub(crate) async fn wait_flushed(&self, gate: u64) {
    if gate < self.entry_seq {
      return;
    }
    let mut rx = self.flushed.subscribe();
    loop {
      if *rx.borrow_and_update() >= gate {
        return;
      }
      if rx.changed().await.is_err() {
        return;
      }
    }
  }
}

struct ConnectionCleanup {
  sink: Arc<ConnectionSink>,
  fan_out: Option<tokio::task::AbortHandle>,
  watches: Arc<std::sync::Mutex<HashMap<String, tokio::task::AbortHandle>>>,
}

impl Drop for ConnectionCleanup {
  fn drop(&mut self) {
    if let Some(fan_out) = self.fan_out.take() {
      fan_out.abort();
    }
    let watches = std::mem::take(
      &mut *self
        .watches
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    for (_, watch) in watches {
      watch.abort();
    }
    self.sink.mark_closed();
  }
}

struct SupervisorClaimRelease {
  role: Arc<std::sync::Mutex<crate::transport::peer::ConnectionRole>>,
  claims: Arc<std::sync::atomic::AtomicUsize>,
}

struct SessionAttachGuard {
  worker: Arc<Worker>,
  token: String,
  pause_command: Option<tokio::task::JoinHandle<()>>,
}

impl SessionAttachGuard {
  fn dispatch_pause(&mut self, command: impl Future<Output = ()> + Send + 'static) {
    let previous = self.pause_command.take();
    self.pause_command = Some(tokio::spawn(async move {
      if let Some(previous) = previous {
        let _ = previous.await;
      }
      command.await;
    }));
  }
}

impl Drop for SessionAttachGuard {
  fn drop(&mut self) {
    self.worker.release_session_attachments(&self.token, true);
    if let Some(last) = self.pause_command.take() {
      let worker = Arc::clone(&self.worker);
      let owner = std::mem::take(&mut self.token);
      tokio::spawn(async move {
        let _ = last.await;
        worker.detach_input_owner(&owner).await;
      });
    }
  }
}

impl Drop for SupervisorClaimRelease {
  fn drop(&mut self) {
    let supervisor = matches!(
      *self.role.lock().unwrap(),
      crate::transport::peer::ConnectionRole::Supervisor { .. }
    );
    if supervisor {
      self
        .claims
        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
  }
}

impl Worker {
  /// # Errors
  /// # Panics
  pub async fn serve(self: Arc<Self>) -> Result<()> {
    *self.recovery.lock().unwrap() = Some(WorkerRecoveryJournal::open(
      &self.config.recovery_journal_path,
    )?);
    super::start_busy_refresh(&self);
    if !self.config.supervisor_socket_path.as_os_str().is_empty() {
      crate::hosting::supervisor_lost::start(self.clone());
    }
    if let Err(error) = crate::socket::prepare_socket_path(&self.config.socket_path).await {
      self.listener_closed.notify_one();
      return Err(error);
    }
    let listener = match eukhe_core::providers::local_transport::endpoint::bind_endpoint(
      &self.config.socket_path,
    )
    .await
    {
      Ok(listener) => listener,
      Err(error) => {
        let error = error.context(format!(
          "bind worker socket {}",
          self.config.socket_path.display()
        ));
        self.listener_closed.notify_one();
        return Err(error);
      }
    };
    crate::socket::bind_capture_gap().await;
    *self.bound_socket_identity.lock().unwrap() =
      eukhe_platform::socket_identity(&self.config.socket_path);
    let accept_error = loop {
      let stream = tokio::select! {
          accepted = listener.accept() => match accepted {
              Ok(accepted) => {
                  if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
                      eprintln!("[worker {}] accepted connection", std::process::id());
                  }
                  accepted
              }
              Err(error) => break Some(anyhow!("worker accept: {error}")),
          },
          () = self.listener_close_requested.notified() => break None,
      };
      let worker = Arc::clone(&self);
      tokio::spawn(async move {
        if let Err(error) = worker.handle_connection(stream).await {
          eprintln!("eukhe-daemon worker connection error: {error:#}");
        }
      });
    };
    drop(listener);
    self.listener_closed.notify_one();
    if let Some(error) = accept_error {
      return Err(error);
    }
    std::future::pending::<Result<()>>().await
  }

  async fn handle_connection(self: Arc<Self>, stream: Box<dyn TransportStream>) -> Result<()> {
    let (reader, writer) = stream.split();
    let writer = Arc::new(tokio::sync::Mutex::new(writer));
    let subscription = self.events.subscribe();
    let entry_seq = self.events.current_seq() + 1;
    let sink = Arc::new(ConnectionSink::new(Arc::clone(&writer), entry_seq));
    let parked_watches: Arc<std::sync::Mutex<HashMap<String, tokio::task::AbortHandle>>> =
      Arc::default();
    let mut connection_cleanup = ConnectionCleanup {
      sink: Arc::clone(&sink),
      fan_out: None,
      watches: Arc::clone(&parked_watches),
    };
    self.events.register(&sink);
    let agent_dir = self.config.agent_dir.clone();
    let factory_capabilities = tokio::task::spawn_blocking(move || {
      crate::observation::factory_activity::advertised_server_capabilities(&agent_dir)
    })
    .await
    .map_err(|error| anyhow::anyhow!("the factory settings read failed: {error:#}"))?;
    let hello = DaemonOutbound::DaemonHello {
      socket_path: self.config.socket_path.to_string_lossy().to_string(),
      protocol: current_protocol_info(),
      schema_id: Some(DAEMON_SCHEMA_ID.to_string()),
      schema_revision: Some(DAEMON_SCHEMA_REVISION),
      app_version: Some(DAEMON_APP_VERSION.to_string()),
      runtime: None,
      supervisor_generation: None,
      supervisor_pid: Some(u64::from(std::process::id())),
      supervisor_owner_token: None,
      supervisor_process_start_id: None,
      supervisor_socket_path: None,
      client_id: crate::util::new_display_id(),
      server_capabilities: factory_capabilities,
      rest: Map::default(),
    };
    let hello_bytes = serde_json::to_vec(&hello)?;
    if let Err(error) = self
      .write_frame(
        &writer,
        &json!({ "kind": "outbound", "outboundType": "daemon_hello" }),
        &hello_bytes,
      )
      .await
    {
      if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
        eprintln!(
          "[worker {}] hello write failed: {error:#}",
          std::process::id()
        );
      }
      return Ok(());
    }

    let role = Arc::new(std::sync::Mutex::new(ConnectionRole::Unauthenticated));

    let _claim_release = SupervisorClaimRelease {
      role: Arc::clone(&role),
      claims: Arc::clone(&self.supervisor_claims),
    };

    let (closed_tx, closed_rx) = tokio::sync::watch::channel(false);

    {
      let worker = Arc::clone(&self);
      let fan_out_sink = Arc::downgrade(&sink);
      let role = Arc::clone(&role);
      let mut closed = closed_rx;
      let task = tokio::spawn(async move {
        let mut events = subscription;
        loop {
          tokio::select! {
              changed = closed.changed() => {
                  let _ = changed;
                  if let Some(sink) = fan_out_sink.upgrade() {
                    sink.mark_closed();
                  }
                  break;
              }
              received = events.recv() => {
                  match received {
                      Ok(frame) => {
                          let (writer, streams) = {
                              let Some(sink) = fan_out_sink.upgrade() else {
                                  break;
                              };
                              (
                                  Arc::clone(&sink.writer),
                                  role.lock().unwrap().streams(frame.outbound_type),
                              )
                          };
                          if streams {
                              let header = json!({
                                  "kind": "outbound",
                                  "outboundType": frame.outbound_type.as_str(),
                                  "activeSessionId": frame.active_session_id,
                              });
                              if worker
                                  .write_frame_segments(&writer, &header, &frame.payload)
                                  .await
                                  .is_err()
                              {
                                  if let Some(sink) = fan_out_sink.upgrade() {
                                      sink.mark_closed();
                                  }
                                  break;
                              }
                          }
                          if let Some(sink) = fan_out_sink.upgrade() {
                              sink.mark_flushed(frame.seq);
                          }
                      }
                      Err(broadcast::error::RecvError::Lagged(_)) => {}
                      Err(broadcast::error::RecvError::Closed) => {
                          if let Some(sink) = fan_out_sink.upgrade() {
                              sink.mark_closed();
                          }
                          break;
                      }
                  }
              }
          }
        }
      });
      connection_cleanup.fan_out = Some(task.abort_handle());
    }

    let connection_token = crate::util::new_display_id();
    let mut attachments = SessionAttachGuard {
      worker: Arc::clone(&self),
      token: connection_token.clone(),
      pause_command: None,
    };
    let mut reader = PrivateFrameReader::new(reader, DEFAULT_PRIVATE_FRAME_LIMITS);
    loop {
      let frame: Option<PrivateFrame> = reader.read_frame().await?;
      let Some(frame) = frame else {
        let _ = closed_tx.send(true);
        break;
      };
      let command_type = frame
        .header
        .get("commandType")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
      let request_id = frame
        .header
        .get("requestId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
      let command = LoopCommand::parse(&command_type);
      let mut payload: Value = serde_json::from_slice(&frame.payload)
        .with_context(|| format!("invalid worker command JSON for {command_type}"))?;
      if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
        eprintln!("[worker {}] got command {command_type}", std::process::id());
      }

      let current_role = role.lock().unwrap().clone();
      match current_role {
        ConnectionRole::Unauthenticated => {
          let outcome = self
            .authenticate_connection(command, &payload, &request_id, &role, &sink)
            .await;
          if outcome == AuthOutcome::Failed {
            let _ = closed_tx.send(true);
            break;
          }
        }
        ConnectionRole::Supervisor { ref generation } => {
          if command == LoopCommand::RegisterPeerTransport {
            let response = self.handle_worker_register_peer_transport(&payload, generation);
            self
              .write_response_frame(&sink, &request_id, response)
              .await;
            continue;
          }
          if command == LoopCommand::Ping {
            let response = response_success(None, "worker_ping", None);
            self
              .write_response_frame(&sink, &request_id, response)
              .await;
            continue;
          }
          if command == LoopCommand::Shutdown || command == LoopCommand::Handover {
            let response = self.dispatch(&command_type, &payload).await;
            let response = if command == LoopCommand::Shutdown && response.success {
              match self.finish_close().await {
                Ok(()) => response,
                Err(error) => response_failure(
                  None,
                  "shutdown",
                  &format!("durable close failed: {error:#}"),
                  None,
                ),
              }
            } else {
              response
            };
            let success = response.success;
            self
              .write_response_frame(&sink, &request_id, response)
              .await;
            if success {
              std::process::exit(0);
            }
            continue;
          }
          if command == LoopCommand::CancelRequest {
            let watch = match serde_json::from_value(payload) {
              Ok(DaemonWorkerCommand::CancelRequest { request_id, .. }) => parked_watches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&request_id),
              Ok(_) | Err(_) => None,
            };
            if let Some(watch) = watch {
              watch.abort();
            }
            continue;
          }
          if matches!(command, LoopCommand::Attach | LoopCommand::Detach) {
            if let Some(object) = payload.as_object_mut() {
              object.remove("connectionToken");
              object.insert(
                "supervisorConnectionToken".to_owned(),
                json!(connection_token),
              );
            }
          }
          let watch = command == LoopCommand::Watch;
          let worker = Arc::clone(&self);
          let sink = Arc::downgrade(&sink);
          let parked = Arc::clone(&parked_watches);
          let mut registry = parked_watches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
          let task_request_id = request_id.clone();
          let task = tokio::spawn(async move {
            let response = worker.answer(&command_type, &payload).await;
            worker
              .write_response_frame_weak(&sink, &task_request_id, response)
              .await;
            if watch {
              parked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&task_request_id);
            }
          });
          if watch {
            registry.insert(request_id, task.abort_handle());
          }
        }
        ConnectionRole::SessionClient { ref session } => {
          if matches!(command, LoopCommand::Attach | LoopCommand::Detach) {
            if let Some(object) = payload.as_object_mut() {
              object.remove("supervisorConnectionToken");
              object.insert("connectionToken".to_string(), json!(connection_token));
            }
          }
          if !peer_command_allowed(&command_type, &payload, &session.grant) {
            self
              .refuse_peer_command(&sink, &request_id, &command_type)
              .await;
            continue;
          }
          let pause = matches!(
            command_type.as_str(),
            "acquire_session_input_pause" | "release_session_input_pause"
          );
          if pause {
            payload["clientId"] = json!(connection_token);
          }
          let ordered =
            pause || (command == LoopCommand::Detach && attachments.pause_command.is_some());
          let worker = Arc::clone(&self);
          let sink = Arc::downgrade(&sink);
          let session = Arc::clone(session);
          let answer = async move {
            let response = worker.answer(&command_type, &payload).await;
            let success = response.success();
            if success {
              match command {
                LoopCommand::Attach => session.mark_attached(),
                LoopCommand::Detach => session.mark_detached(),
                LoopCommand::WorkerAuth
                | LoopCommand::PeerAuth
                | LoopCommand::RegisterPeerTransport
                | LoopCommand::Ping
                | LoopCommand::Shutdown
                | LoopCommand::Handover
                | LoopCommand::CancelRequest
                | LoopCommand::Watch
                | LoopCommand::Dispatched => {}
              }
            }
            worker
              .write_response_frame_weak(&sink, &request_id, response)
              .await;
          };
          if ordered {
            attachments.dispatch_pause(answer);
          } else {
            tokio::spawn(answer);
          }
        }
        ConnectionRole::PeerWorker { ref session } => {
          if !worker_peer_command_allowed(&command_type, &payload, &session.grant) {
            self
              .refuse_peer_command(&sink, &request_id, &command_type)
              .await;
            continue;
          }
          let worker = Arc::clone(&self);
          let sink = Arc::downgrade(&sink);
          tokio::spawn(async move {
            let response = worker.dispatch(&command_type, &payload).await;
            worker
              .write_response_frame_weak(&sink, &request_id, response)
              .await;
          });
        }
      }
    }
    Ok(())
  }

  async fn authenticate_connection(
    self: &Arc<Self>,
    command: LoopCommand,
    payload: &Value,
    request_id: &str,
    role: &Arc<std::sync::Mutex<ConnectionRole>>,
    sink: &ConnectionSink,
  ) -> AuthOutcome {
    if command == LoopCommand::PeerAuth {
      return self.handle_peer_auth(payload, request_id, role, sink).await;
    }
    if command != LoopCommand::WorkerAuth || !self.authenticate(payload) {
      let failure = response_failure(
        Some(request_id),
        "worker_auth",
        "Worker authentication failed",
        None,
      );
      self.write_response_frame(sink, request_id, failure).await;
      return AuthOutcome::Failed;
    }
    if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
      eprintln!("[worker {}] auth ok", std::process::id());
    }
    let generation = payload
      .get("supervisorGeneration")
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_string();
    let mut capabilities = vec!["agent_roster".to_string()];
    if !self.config.worker_instance_id.is_empty() {
      capabilities.push("direct_peer_transport".to_string());
    }
    let success = response_success(
      Some(request_id),
      "worker_auth",
      Some(json!({ "capabilities": capabilities })),
    );
    *role.lock().unwrap() = ConnectionRole::Supervisor { generation };
    self
      .supervisor_claims
      .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    self.write_response_frame(sink, request_id, success).await;
    AuthOutcome::Authenticated
  }

  fn authenticate(&self, payload: &Value) -> bool {
    let token = payload
      .get("token")
      .and_then(Value::as_str)
      .unwrap_or_default();
    if token.is_empty() || token != self.config.token {
      return false;
    }
    if payload
      .get("supervisorGeneration")
      .and_then(Value::as_str)
      .is_none()
    {
      return false;
    }
    let pid = payload
      .get("supervisorPid")
      .and_then(Value::as_u64)
      .unwrap_or(0);
    if pid == 0 {
      return false;
    }
    if payload
      .get("supervisorSocketPath")
      .and_then(Value::as_str)
      .is_none()
    {
      return false;
    }
    if let Some(instance) = payload
      .get("workerInstanceId")
      .filter(|value| !value.is_null())
    {
      let id = instance.as_str();
      if id != Some("") && id != Some(self.config.worker_instance_id.as_str()) {
        return false;
      }
    }
    true
  }

  pub(crate) async fn write_frame(
    &self,
    writer: &Arc<tokio::sync::Mutex<Box<dyn eukhe_platform::transport::AsyncWriteHalf>>>,
    header: &Value,
    payload: &[u8],
  ) -> Result<()> {
    let mut guard = writer.lock().await;
    write_frame(&mut *guard, header, payload, DEFAULT_PRIVATE_FRAME_LIMITS)
      .await
      .context("write private frame")
  }

  pub(crate) async fn write_frame_segments(
    &self,
    writer: &Arc<tokio::sync::Mutex<Box<dyn eukhe_platform::transport::AsyncWriteHalf>>>,
    header: &Value,
    payload: &[u8],
  ) -> Result<()> {
    let mut guard = writer.lock().await;
    write_frame_segments(&mut *guard, header, payload, DEFAULT_PRIVATE_FRAME_LIMITS)
      .await
      .context("write private frame")
  }

  async fn refuse_peer_command(&self, sink: &ConnectionSink, request_id: &str, command_type: &str) {
    let failure = response_failure(
      Some(request_id),
      command_type,
      PEER_COMMAND_NOT_ALLOWED,
      None,
    );
    self.write_response_frame(sink, request_id, failure).await;
  }

  pub(crate) async fn write_response_frame(
    &self,
    sink: &ConnectionSink,
    request_id: &str,
    response: impl Into<WorkerAnswer>,
  ) {
    sink.wait_flushed(self.events.current_seq()).await;
    let mut header = json!({
        "kind": "outbound",
        "requestId": request_id,
        "outboundType": OutboundType::Response.as_str(),
    });
    let payload = match response.into() {
      WorkerAnswer::Typed(response) => {
        if matches!(response.command.as_str(), "attach" | "reattach") {
          header["ok"] = json!(response.success);
          if let Some(active_session_id) = response
            .data
            .as_ref()
            .and_then(|data| data.get("activeSessionId"))
            .and_then(Value::as_str)
          {
            header["activeSessionId"] = json!(active_session_id);
          }
        }
        crate::protocol::response_line_bytes(&response)
      }
      WorkerAnswer::Attached {
        active_session_id,
        line,
      } => {
        header["ok"] = json!(true);
        header["activeSessionId"] = json!(active_session_id);
        line
      }
    };
    tokio::select! {
      biased;
      () = sink.closed() => {}
      result = self.write_frame_segments(&sink.writer, &header, &payload) => {
        if let Err(error) = result {
          eprintln!("eukhe-daemon worker response write failed: {error:#}");
        }
      }
    }
  }

  async fn write_response_frame_weak(
    &self,
    sink: &std::sync::Weak<ConnectionSink>,
    request_id: &str,
    response: impl Into<WorkerAnswer>,
  ) {
    if let Some(sink) = sink.upgrade() {
      self.write_response_frame(&sink, request_id, response).await;
    }
  }
}

impl Worker {
  async fn run_limit_error(hosted: &super::HostedSession) -> Option<String> {
    let main = hosted.main().ok()?.id();
    let storage = Arc::clone(hosted.harness().storage());
    let detail = hosted
      .harness()
      .read_on_line(async move {
        let query = SubmissionQuery {
          conversation_id: Some(main),
          status: None,
          order: Some(ScanOrder::Descending),
        };
        let mut cursor = None;
        loop {
          let page = storage
            .scan_submissions(&query, 8, cursor.as_ref(), &BACKGROUND_CONTEXT)
            .await?;
          let newest = page
            .items
            .into_iter()
            .find_map(|record| match record.state {
              SubmissionState::Input(InputSubmission::Unanswered {
                entry: Some(_),
                reason,
                detail,
              }) => Some(detail.filter(|_| reason == "run_limit")),
              SubmissionState::Input(
                InputSubmission::Placed { .. } | InputSubmission::Done { .. },
              ) => Some(None),
              SubmissionState::Input(
                InputSubmission::Queued | InputSubmission::Unanswered { entry: None, .. },
              )
              | SubmissionState::Write(_) => None,
            });
          match (newest, page.next) {
            (Some(detail), _) => return Ok(detail),
            (None, Some(next)) => cursor = Some(next),
            (None, None) => return Ok(None),
          }
        }
      })
      .await
      .ok()??;
    detail.as_str().map(str::to_owned)
  }

  pub(crate) async fn answer(&self, command_type: &str, payload: &Value) -> WorkerAnswer {
    if let "attach" = command_type {
      self.attach_answer(payload).await
    } else {
      WorkerAnswer::Typed(self.dispatch(command_type, payload).await)
    }
  }

  pub(crate) async fn handle_attach(&self, payload: &Value) -> DaemonResponse {
    match self.attach_answer(payload).await {
      WorkerAnswer::Typed(response) => response,
      WorkerAnswer::Attached { line, .. } => serde_json::from_slice(&line)
        .unwrap_or_else(|error| response_failure(None, "attach", &error.to_string(), None)),
    }
  }

  async fn attach_answer(&self, payload: &Value) -> WorkerAnswer {
    let pinned =
      payload.get("expectedSessionId").is_some() || payload.get("expectedSessionFile").is_some();
    let _gate = if pinned {
      Some(self.replacement_gate.lock().await)
    } else {
      None
    };
    let hosted = match self.ready_session() {
      Ok(hosted) => hosted,
      Err(error) => {
        return WorkerAnswer::Typed(crate::protocol::result_response(None, "attach", Err(error)));
      }
    };
    let run_limit_error = Self::run_limit_error(&hosted).await;
    self.poke_context_tree_refresh();
    let client_id = payload_client_id(payload);
    let client_kind = payload
      .get("clientKind")
      .and_then(|kind| DaemonClientKind::deserialize(kind).ok())
      .unwrap_or_default();
    let capabilities = payload_strings(payload, "capabilities")
      .map_or_else(default_client_capabilities, |array| {
        normalize_client_capabilities(&array)
      });
    let slim = capabilities.iter().any(|cap| cap == "slim_attach");
    let client_capabilities =
      payload_strings(payload, "clientCapabilities").unwrap_or(capabilities);
    let resume_cursor = payload
      .get("resumeCursor")
      .cloned()
      .filter(|value| !value.is_null())
      .and_then(|value| serde_json::from_value::<DaemonResumeCursor>(value).ok());

    let waiting_on = super::summary::read_waiting_on(&hosted).await;
    let settings = self.connection_settings();
    let mut core = self.core.lock().unwrap();
    if hosted.binding.current().is_none() || (pinned && !core.matches_expected_session(payload)) {
      return WorkerAnswer::Typed(response_failure(
        None,
        "attach",
        "The worker no longer hosts the requested session",
        None,
      ));
    }
    core.note_waiting_on(waiting_on);
    let token = payload
      .get("connectionToken")
      .or_else(|| payload.get("supervisorConnectionToken").filter(|_| pinned));
    let retained = if let Some(token) = token.and_then(Value::as_str) {
      self.register_session_attach(token, &client_id)
    } else {
      true
    };
    if retained {
      core.left_at_ms = None;
      let watch = client_kind == DaemonClientKind::Watch;
      if pinned && !core.pinned_client_ids.contains(&client_id) {
        core.pinned_client_ids.push(client_id.clone());
      }
      let editor = !watch
        && client_capabilities
          .iter()
          .any(|cap| cap == crate::hosting::editor_permission::EDITOR_PERMISSION_CAPABILITY);
      core.editor_client_ids.retain(|id| id != &client_id);
      if editor {
        core.editor_client_ids.push(client_id.clone());
      }
      if watch {
        core.attached_client_ids.retain(|id| id != &client_id);
      } else if !core.attached_client_ids.iter().any(|id| id == &client_id) {
        core.attached_client_ids.push(client_id.clone());
      }
    }
    let summary = self.summary_snapshot_locked(&core);
    let images = if crate::snapshot_stream::wants_image_elision(&client_capabilities) {
      ImagePayloads::Elided
    } else {
      ImagePayloads::Kept
    };
    let mut state = self.connection_state_base_locked(&core, &settings, summary.model());
    state.run_limit_error = run_limit_error;
    let last_event_sequence = core.last_event_sequence;
    let generation = core.generation.clone();
    let active_session_id = core.active_session_id.clone();
    let replay =
      create_daemon_replay_info(resume_cursor.as_ref(), last_event_sequence, &generation);
    let cursor = json!({ "generation": generation, "sequence": last_event_sequence });
    let mirror = core.view.as_ref().map(|view| view.translator.mirror());
    let transcript = AttachTranscript {
      entries: mirror.map_or_default(|mirror| mirror.entries.clone()),
      partial: mirror.and_then(|mirror| mirror.partial.clone()),
      images,
    };
    drop(core);
    let summary = summary.finish_connection(&mut state);
    let summary_value = serde_json::to_value(&summary).unwrap_or(Value::Null);
    let state_value = serde_json::to_value(&state).unwrap_or(Value::Null);
    let line = crate::protocol::success_line_bytes(
      "attach",
      &AttachResult {
        protocol: json!({ "name": "eukhe.daemon", "version": 7 }),
        active_session_id: &active_session_id,
        state: (!slim).then_some(&summary_value),
        messages: (!slim).then_some(&transcript),
        snapshot: AttachSnapshot {
          active_session_id: &active_session_id,
          summary: &summary_value,
          state: &state_value,
          messages: &transcript,
          last_event_sequence,
          last_event_cursor: &cursor,
          children: &[],
        },
        replay: json!(replay),
        last_event_sequence,
        last_event_cursor: &cursor,
        client: json!({
            "id": client_id,
            "capabilities": client_capabilities,
        }),
      },
    );
    {
      if let Some(config) = client_herdr_config(payload) {
        let (active, session_ref, rlm_depth) = {
          let core = self.core.lock().unwrap();
          (
            core.is_busy(),
            Worker::herdr_session_ref(&core),
            core.rlm_depth,
          )
        };
        if rlm_depth == 0 {
          let mut slot = self.herdr.lock().unwrap();
          if !slot.enabled() {
            *slot = self.start_herdr_reporter(config, active, session_ref);
          }
        }
      }
    }

    (line).map_or_else(
      |error| {
        WorkerAnswer::Typed(response_failure(
          None,
          "attach",
          &format!("Session attach result could not be serialized: {error}"),
          None,
        ))
      },
      |line| WorkerAnswer::Attached {
        active_session_id,
        line,
      },
    )
  }

  pub(crate) fn register_session_attach(&self, token: &str, client_id: &str) -> bool {
    let mut attachments = self.session_attachments.lock().unwrap();
    if self.released_attach_tokens.lock().unwrap().contains(token) {
      return false;
    }
    let ids = attachments.entry(token.to_string()).or_default();
    if !ids.iter().any(|id| id == client_id) {
      ids.push(client_id.to_string());
    }
    true
  }

  fn held_elsewhere(&self, client_id: &str) -> bool {
    self
      .session_attachments
      .lock()
      .unwrap()
      .values()
      .any(|other| other.iter().any(|entry| entry.as_str() == client_id))
  }

  fn release_attached_clients(&self, core: &mut super::SessionCore, ids: &[String]) {
    let had_attached = !core.attached_client_ids.is_empty();
    for id in ids {
      if !self.held_elsewhere(id) {
        self.side_questions.abort_for_client(id);
        core.attached_client_ids.retain(|entry| entry != id);
        core.editor_client_ids.retain(|entry| entry != id);
        core.pinned_client_ids.retain(|entry| entry != id);
      }
    }
    if had_attached && core.attached_client_ids.is_empty() {
      core.left_at_ms = Some(crate::util::now_ms());
      self.park_notify.notify_one();
    }
    self.editor_permissions.detached(core);
  }

  pub(crate) fn release_session_attachments(&self, token: &str, final_release: bool) {
    if final_release {
      let mut released = self.released_attach_tokens.lock().unwrap();
      if released.len() >= 8192 {
        released.clear();
      }
      released.insert(token.to_string());
    }
    let mut core = self.core.lock().unwrap();
    let ids = {
      let mut attachments = self.session_attachments.lock().unwrap();
      attachments.remove(token).unwrap_or_default()
    };
    if ids.is_empty() {
      return;
    }
    self.release_attached_clients(&mut core, &ids);
  }

  async fn detach_input_owner(&self, owner: &str) {
    if let Err(error) = self.release_input_pauses_for_detach(owner).await {
      eprintln!("eukhe-daemon worker: resuming paused inputs failed: {error}");
    }
  }

  pub(crate) async fn handle_detach(&self, payload: &Value) -> DaemonResponse {
    let client_id = payload_client_id(payload);
    let token = payload.get("connectionToken").and_then(Value::as_str);
    self.detach_input_owner(token.unwrap_or(&client_id)).await;
    if let Some(token) = token {
      self.release_session_attachments(token, false);
    }
    // A supervisor socket carries many clients. An explicit detach releases
    // just this one; socket loss releases all remaining attachments together.
    if let Some(token) = payload
      .get("supervisorConnectionToken")
      .and_then(Value::as_str)
    {
      let mut attachments = self.session_attachments.lock().unwrap();
      if let Some(ids) = attachments.get_mut(token) {
        ids.retain(|id| id != &client_id);
      }
    }
    let mut core = self.core.lock().unwrap();
    self.release_attached_clients(&mut core, std::slice::from_ref(&client_id));
    drop(core);
    response_success(None, "detach", None)
  }
}

#[cfg(test)]
#[path = "retention_tests.rs"]
mod retention_tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_types::daemon::{
  is_session_plane_daemon_command, DaemonCommand, DaemonCommandEnvelope, DaemonCommandFrameType,
  DaemonProtocolInfo, DaemonResponse, SessionEvent, DAEMON_PROTOCOL_NAME, DAEMON_PROTOCOL_VERSION,
};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use crate::direct_transport::{
  connect_direct, read_session_transport_ticket, DirectLink, DIRECT_PEER_TRANSPORT_CAPABILITY,
  TICKET_TIMEOUT_MS,
};

mod budget;
mod errors;
#[cfg(test)]
mod tests;
mod undo;

pub(crate) use errors::Peer;
pub use errors::{
  is_connect_failure, is_daemon_rejection, is_daemon_timeout, is_daemon_unreachable,
  is_foreign_daemon, is_kernel_not_running, is_session_connection_closed,
  rejected_provider_unauthenticated, CommandFailed, DaemonTimeout, ForeignDaemon, ForeignGreeting,
  RequestRejected,
};
use errors::{response_data_or_error, ConnectionClosed, DaemonConnectFailed};

pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 30_000;
pub const LONG_RUNNING_REQUEST_TIMEOUT_MS: u64 = 600_000;
pub const CONNECT_TIMEOUT_MS: u64 = 3_000;
pub const HELLO_TIMEOUT_MS: u64 = 15_000;
pub(crate) const CONNECT_ATTEMPTS: u32 = 3;
const CONNECT_RETRY_BACKOFF_MS: u64 = 1_000;

const KEPT_LINE_BYTES: usize = 64 * 1024;

const SUPERVISOR_REQUEST_PREFIX: &str = "daemon_";

pub(crate) const DIRECT_REQUEST_PREFIX: &str = "direct_";

#[derive(Debug, Clone)]
pub enum DaemonClientEvent {
  SessionEvent {
    active_session_id: String,
    event: Box<SessionEvent>,
    meta_sequence: u64,
  },
  UndecodableSessionEvent {
    active_session_id: String,
    error: String,
  },
  SessionClosed {
    active_session_id: String,
    reason: String,
  },
  DirectLinkLost {
    active_session_id: String,
  },
  SessionListItem {
    session: Value,
    request_id: String,
  },
  SessionListProgress {
    loaded: u64,
    total: u64,
  },
  DaemonClosing {
    reason: String,
  },
  SideQuestionEvent {
    active_session_id: String,
    event: Value,
  },
  RosterUpdate {
    changed: Vec<Value>,
    removed: Vec<String>,
    resync: bool,
  },
  HeartbeatsChanged,
  SessionBinding {
    previous_active_session_id: String,
    active_session_id: String,
  },
  StateTreeUpdate {
    active_session_id: String,
    update: eukhe_types::daemon::StateTreeRecords,
  },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InboundFrame<'a> {
  #[serde(rename = "type", default)]
  kind: Option<FrameKind>,
  #[serde(borrow, default)]
  active_session_id: Option<&'a RawValue>,
  #[serde(borrow, default)]
  previous_active_session_id: Option<&'a RawValue>,
  #[serde(borrow, default)]
  event: Option<&'a RawValue>,
  #[serde(borrow, default)]
  meta: Option<&'a RawValue>,
  #[serde(borrow, default)]
  reason: Option<&'a RawValue>,
  #[serde(borrow, default)]
  session: Option<&'a RawValue>,
  #[serde(borrow, default)]
  id: Option<&'a RawValue>,
  #[serde(borrow, default)]
  loaded: Option<&'a RawValue>,
  #[serde(borrow, default)]
  total: Option<&'a RawValue>,
  #[serde(borrow, default)]
  changed: Option<&'a RawValue>,
  #[serde(borrow, default)]
  removed: Option<&'a RawValue>,
  #[serde(borrow, default)]
  resync: Option<&'a RawValue>,
  #[serde(borrow, default)]
  update: Option<&'a RawValue>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum FrameKind {
  DaemonHello,
  Response,
  SessionEvent,
  SessionClosed,
  SideQuestionEvent,
  SessionListItem,
  SessionListProgress,
  DaemonClosing,
  RosterUpdate,
  HeartbeatsChanged,
  StateTreeUpdate,
  SessionBinding,
  #[serde(other)]
  Other,
}

#[derive(Deserialize)]
struct FrameMeta {
  #[serde(default)]
  sequence: Option<u64>,
  #[serde(default)]
  cursor: Option<FrameCursor>,
}

#[derive(Deserialize)]
struct FrameCursor {
  #[serde(default)]
  sequence: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionEventFrame<'a> {
  #[serde(rename = "type")]
  _kind: SessionEventFrameKind,
  #[serde(borrow, default)]
  active_session_id: Option<&'a RawValue>,
  #[serde(default)]
  event: Option<Box<SessionEvent>>,
  #[serde(borrow, default)]
  meta: Option<&'a RawValue>,
}

// Both readers probe every frame as a session event. Reject other kinds without
// formatting an unknown-variant diagnostic that the probe would discard.
#[derive(Deserialize)]
#[serde(try_from = "FrameKind")]
struct SessionEventFrameKind;

impl TryFrom<FrameKind> for SessionEventFrameKind {
  type Error = &'static str;

  fn try_from(kind: FrameKind) -> Result<Self, Self::Error> {
    if matches!(kind, FrameKind::SessionEvent) {
      Ok(Self)
    } else {
      Err("not a session event")
    }
  }
}

impl SessionEventFrame<'_> {
  fn into_client_event(self) -> DaemonClientEvent {
    let active_session_id = field(self.active_session_id);
    match self.event {
      Some(event) => DaemonClientEvent::SessionEvent {
        active_session_id,
        event,
        meta_sequence: meta_sequence(self.meta),
      },
      None => DaemonClientEvent::UndecodableSessionEvent {
        active_session_id,
        error: "the frame carries no event".to_string(),
      },
    }
  }
}

fn decode<'a, T: Deserialize<'a>>(raw: Option<&'a RawValue>) -> Option<T> {
  serde_json::from_str(raw?.get()).ok()
}

fn field<'a, T: Deserialize<'a> + Default>(raw: Option<&'a RawValue>) -> T {
  decode(raw).unwrap_or_default()
}

fn meta_sequence(meta: Option<&RawValue>) -> u64 {
  decode::<FrameMeta>(meta)
    .and_then(|meta| {
      meta
        .sequence
        .or_else(|| meta.cursor.and_then(|cursor| cursor.sequence))
    })
    .unwrap_or_default()
}

pub(crate) fn client_event_from_json(json: &[u8]) -> Option<DaemonClientEvent> {
  if let Ok(frame) = serde_json::from_slice::<SessionEventFrame>(json) {
    return Some(frame.into_client_event());
  }
  client_event_from_frame(&serde_json::from_slice(json).ok()?)
}

fn client_event_from_frame(frame: &InboundFrame<'_>) -> Option<DaemonClientEvent> {
  match frame.kind? {
    FrameKind::SessionEvent => {
      let active_session_id = field(frame.active_session_id);
      let event = frame
        .event
        .ok_or_else(|| "the frame carries no event".to_string())
        .and_then(|event| serde_json::from_str(event.get()).map_err(|error| error.to_string()));
      Some(match event {
        Ok(event) => DaemonClientEvent::SessionEvent {
          active_session_id,
          event: Box::new(event),
          meta_sequence: meta_sequence(frame.meta),
        },
        Err(error) => DaemonClientEvent::UndecodableSessionEvent {
          active_session_id,
          error,
        },
      })
    }
    FrameKind::SessionClosed => Some(DaemonClientEvent::SessionClosed {
      active_session_id: field(frame.active_session_id),
      reason: field(frame.reason),
    }),
    FrameKind::SideQuestionEvent => Some(DaemonClientEvent::SideQuestionEvent {
      active_session_id: field(frame.active_session_id),
      event: field(frame.event),
    }),
    FrameKind::SessionListItem => Some(DaemonClientEvent::SessionListItem {
      session: field(frame.session),
      request_id: field(frame.id),
    }),
    FrameKind::SessionListProgress => Some(DaemonClientEvent::SessionListProgress {
      loaded: field(frame.loaded),
      total: field(frame.total),
    }),
    FrameKind::DaemonClosing => Some(DaemonClientEvent::DaemonClosing {
      reason: field(frame.reason),
    }),
    FrameKind::RosterUpdate => Some(DaemonClientEvent::RosterUpdate {
      changed: field(frame.changed),
      removed: field::<Vec<Value>>(frame.removed)
        .into_iter()
        .filter_map(|id| id.as_str().map(str::to_string))
        .collect(),
      resync: field(frame.resync),
    }),
    FrameKind::HeartbeatsChanged => Some(DaemonClientEvent::HeartbeatsChanged),
    FrameKind::StateTreeUpdate => {
      decode(frame.update).map(|update| DaemonClientEvent::StateTreeUpdate {
        active_session_id: field(frame.active_session_id),
        update,
      })
    }
    FrameKind::SessionBinding => Some(DaemonClientEvent::SessionBinding {
      previous_active_session_id: field(frame.previous_active_session_id),
      active_session_id: field(frame.active_session_id),
    }),
    FrameKind::DaemonHello | FrameKind::Response | FrameKind::Other => None,
  }
}

type Reply = oneshot::Receiver<Result<DaemonResponse>>;

#[derive(Debug, Default)]
pub(crate) struct Shared {
  pending: Mutex<HashMap<String, oneshot::Sender<Result<DaemonResponse, anyhow::Error>>>>,
  pub(crate) next_direct_link: AtomicU64,
}

#[derive(Debug)]
pub(crate) struct ConnectionLifetime {
  closed_tx: tokio::sync::watch::Sender<bool>,
  shared: Arc<Shared>,
  pub(crate) request_prefix: String,
  peer: Peer,
}

impl ConnectionLifetime {
  pub(crate) fn new(shared: Arc<Shared>, request_prefix: String, peer: Peer) -> Self {
    let (closed_tx, _) = tokio::sync::watch::channel(false);
    Self {
      closed_tx,
      shared,
      request_prefix,
      peer,
    }
  }

  pub(crate) fn is_closed(&self) -> bool {
    *self.closed_tx.borrow()
  }

  pub(crate) fn close(&self) {
    self.closed_tx.send_if_modified(|closed| {
      if *closed {
        return false;
      }
      *closed = true;
      self.shared.fail_pending(&self.request_prefix, self.peer);
      true
    });
  }

  pub(crate) async fn closed(&self) {
    let mut closed_rx = self.closed_tx.subscribe();
    while !*closed_rx.borrow_and_update() {
      if closed_rx.changed().await.is_err() {
        break;
      }
    }
  }
}

struct PendingRequest<'a> {
  shared: &'a Shared,
  id: &'a str,
  reply: Reply,
}

impl Drop for PendingRequest<'_> {
  fn drop(&mut self) {
    self.reply.close();
    let mut pending = self.shared.pending.lock().unwrap();
    if pending.get(self.id).is_some_and(oneshot::Sender::is_closed) {
      pending.remove(self.id);
    }
  }
}

impl PendingRequest<'_> {
  async fn wait(
    mut self,
    timeout_ms: u64,
    socket: impl std::fmt::Display,
    peer: Peer,
  ) -> Result<DaemonResponse> {
    match tokio::time::timeout(Duration::from_millis(timeout_ms), &mut self.reply).await {
      Ok(Ok(result)) => result,
      Ok(Err(_)) => {
        let closed = match peer {
          Peer::Daemon => "Connection to the Eukhe daemon closed",
          Peer::Session => "the direct session connection closed",
        };
        Err(anyhow!(ConnectionClosed {
          peer,
          message: format!("{closed}. Socket: {socket}.").into(),
        }))
      }
      Err(_) => {
        let name = match peer {
          Peer::Daemon => "Eukhe daemon",
          Peer::Session => "session",
        };
        Err(anyhow!(DaemonTimeout(format!(
          "Timed out after {timeout_ms}ms waiting for the {name} response. Socket: {socket}."
        ))))
      }
    }
  }
}

impl Shared {
  fn register(&self, id: String) -> Reply {
    let (tx, rx) = oneshot::channel();
    self.pending.lock().unwrap().insert(id, tx);
    rx
  }

  pub(crate) fn resolve(&self, id: &str, payload: &[u8]) {
    let Ok(response) = serde_json::from_slice(payload) else {
      return;
    };
    if let Some(tx) = self.pending.lock().unwrap().remove(id) {
      let _ = tx.send(Ok(response));
    }
  }

  fn fail_pending(&self, prefix: &str, peer: Peer) {
    let message = match peer {
      Peer::Daemon => "the daemon connection closed",
      Peer::Session => "the session connection closed",
    };
    let mut pending = self.pending.lock().unwrap();
    for (_, tx) in pending.extract_if(|id, _| id.starts_with(prefix)) {
      let _ = tx.send(Err(anyhow!(ConnectionClosed {
        peer,
        message: message.into(),
      })));
    }
  }
}

#[derive(Clone)]
pub struct DaemonClient {
  socket_path: PathBuf,
  client_id: String,
  protocol: DaemonProtocolInfo,
  hello: Value,
  next_request_id: Arc<AtomicU64>,
  shared: Arc<Shared>,
  writer: mpsc::UnboundedSender<String>,
  connection: Arc<ConnectionLifetime>,
  direct: std::sync::Arc<crate::direct_transport::DirectState>,
  reader_dead_rx: tokio::sync::watch::Receiver<bool>,
}

const TUI_CLIENT_NAME: &str = "daemon-tui";

fn request_timeout(command: &DaemonCommand) -> u64 {
  match command {
    DaemonCommand::PromptAndWait { .. } | DaemonCommand::WaitForIdle { .. } => {
      LONG_RUNNING_REQUEST_TIMEOUT_MS
    }
    _ => DEFAULT_REQUEST_TIMEOUT_MS,
  }
}

async fn greet(
  hello_rx: oneshot::Receiver<std::result::Result<Value, ForeignGreeting>>,
  hello_timeout_ms: u64,
  socket_path: &Path,
  keep_foreign: bool,
) -> Result<(Value, DaemonProtocolInfo)> {
  let greeting = tokio::time::timeout(Duration::from_millis(hello_timeout_ms), hello_rx)
    .await
    .map_err(|_| {
      DaemonTimeout(format!(
        "Timed out after {hello_timeout_ms}ms waiting for the Eukhe daemon handshake. Socket: {}.",
        socket_path.display()
      ))
    })?
    .map_err(|_| ConnectionClosed {
      peer: Peer::Daemon,
      message: "the daemon connection closed before the handshake".into(),
    })?
    .map_err(|greeting| {
      anyhow::Error::new(ForeignDaemon {
        socket_path: socket_path.to_path_buf(),
        greeting,
      })
    })?;
  let mut protocol = greeting
    .get("protocol")
    .and_then(|protocol| DaemonProtocolInfo::deserialize(protocol).ok())
    .unwrap_or_else(|| DaemonProtocolInfo {
      name: DAEMON_PROTOCOL_NAME.to_string(),
      version: DAEMON_PROTOCOL_VERSION,
    });
  if protocol.name == DAEMON_PROTOCOL_NAME {
    protocol.version = protocol.version.min(DAEMON_PROTOCOL_VERSION);
  } else if !keep_foreign {
    return Err(anyhow::Error::new(ForeignDaemon {
      socket_path: socket_path.to_path_buf(),
      greeting: ForeignGreeting::Protocol(protocol.name),
    }));
  }
  Ok((greeting, protocol))
}

impl DaemonClient {
  /// # Errors
  pub async fn connect(
    socket_path: &Path,
  ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
    Self::connect_named(socket_path, TUI_CLIENT_NAME).await
  }

  /// # Errors
  pub async fn connect_named(
    socket_path: &Path,
    client_name: &str,
  ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
    Self::open(socket_path, client_name, HELLO_TIMEOUT_MS, false).await
  }

  /// # Errors
  pub async fn connect_probe(
    socket_path: &Path,
    hello_timeout_ms: u64,
  ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
    Self::open(socket_path, TUI_CLIENT_NAME, hello_timeout_ms, true).await
  }

  // One connection's setup in order (connect, hello, reader and writer
  // pumps); splitting it would scatter the handshake's single flow.
  #[allow(clippy::too_many_lines)]
  async fn open(
    socket_path: &Path,
    client_name: &str,
    hello_timeout_ms: u64,
    keep_foreign: bool,
  ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
    let connect = tokio::time::timeout(
      Duration::from_millis(CONNECT_TIMEOUT_MS),
      eukhe_platform::transport::connect_transport(
        socket_path,
        eukhe_bend::rules::server_peer::PEER_RULES,
      ),
    )
    .await
    .map_err(|_| {
      anyhow::Error::new(DaemonConnectFailed::TimedOut {
        timeout_ms: CONNECT_TIMEOUT_MS,
        socket_path: socket_path.to_path_buf(),
      })
    })?
    .with_context(|| DaemonConnectFailed::Refused {
      socket_path: socket_path.to_path_buf(),
    })?;

    let (reader_half, writer_half) = connect.split();
    let (line_tx, mut line_rx) = mpsc::unbounded_channel::<String>();
    let (event_tx, event_rx) = mpsc::unbounded_channel::<DaemonClientEvent>();
    let retained_event_tx = event_tx.clone();
    let (reader_dead_tx, reader_dead_rx) = tokio::sync::watch::channel(false);
    let (hello_tx, hello_rx) = oneshot::channel::<std::result::Result<Value, ForeignGreeting>>();
    let shared = Arc::new(Shared::default());
    let reader_shared = Arc::clone(&shared);
    let connection = Arc::new(ConnectionLifetime::new(
      Arc::clone(&shared),
      SUPERVISOR_REQUEST_PREFIX.to_string(),
      Peer::Daemon,
    ));
    let writer_connection = Arc::clone(&connection);
    let reader_connection = Arc::clone(&connection);

    tokio::spawn(async move {
      let mut writer = writer_half;
      tokio::select! {
        biased;
        () = writer_connection.closed() => {}
        () = async {
          while let Some(line) = line_rx.recv().await {
            let mut payload = line.into_bytes();
            payload.push(b'\n');
            if writer.write_all(&payload).await.is_err() {
              break;
            }
          }
        } => {}
      }
      writer_connection.close();
      let _ = writer.shutdown().await;
    });

    let reader_task = tokio::spawn(async move {
      let mut reader = BufReader::new(reader_half);
      let mut line = String::new();
      let mut hello_tx = Some(hello_tx);
      tokio::select! {
        biased;
        () = reader_connection.closed() => {}
        () = async {
      loop {
        if line.capacity() > KEPT_LINE_BYTES {
          line = String::new();
        } else {
          line.clear();
        }
        let Ok(1..) = reader.read_line(&mut line).await else {
          break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
          continue;
        }
        let unparseable = || ForeignGreeting::Unparseable(trimmed.chars().take(120).collect());
        if let Ok(frame) = serde_json::from_str::<SessionEventFrame>(trimmed) {
          let _ = event_tx.send(frame.into_client_event());
          continue;
        }
        let Ok(frame) = serde_json::from_str::<InboundFrame>(trimmed) else {
          if let Some(tx) = hello_tx.take() {
            let _ = tx.send(Err(unparseable()));
          }
          continue;
        };
        if let Some(FrameKind::DaemonHello) = frame.kind {
          if let Some(tx) = hello_tx.take() {
            let _ = tx.send(serde_json::from_str(trimmed).map_err(|_| unparseable()));
          }
        } else if let Some(FrameKind::Response) = frame.kind {
          let id: std::borrow::Cow<'_, str> = field(frame.id);
          reader_shared.resolve(&id, trimmed.as_bytes());
        } else if let Some(event) = client_event_from_frame(&frame) {
          let _ = event_tx.send(event);
        }
      }
        } => {}
      }
      reader_connection.close();
      let _ = reader_dead_tx.send(true);
    });

    let (hello, protocol) = match greet(hello_rx, hello_timeout_ms, socket_path, keep_foreign).await
    {
      Ok(greeting) => greeting,
      Err(error) => {
        connection.close();
        reader_task.abort();
        return Err(error);
      }
    };

    Ok((
      DaemonClient {
        socket_path: socket_path.to_path_buf(),
        client_id: format!("{client_name}:{}", std::process::id()),
        protocol,
        hello,
        next_request_id: Arc::new(AtomicU64::new(0)),
        shared,
        writer: line_tx,
        connection,
        direct: std::sync::Arc::new(crate::direct_transport::DirectState::new(retained_event_tx)),
        reader_dead_rx,
      },
      event_rx,
    ))
  }

  #[must_use]
  pub fn reader_dead(&self) -> tokio::sync::watch::Receiver<bool> {
    self.reader_dead_rx.clone()
  }

  #[must_use]
  pub fn socket_path(&self) -> &Path {
    &self.socket_path
  }

  /// # Errors
  pub async fn connect_with_retry(
    socket_path: &Path,
  ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
    let mut delay = CONNECT_RETRY_BACKOFF_MS;
    for _ in 1..CONNECT_ATTEMPTS {
      if let Ok(pair) = Self::connect(socket_path).await {
        return Ok(pair);
      }
      tokio::time::sleep(Duration::from_millis(delay)).await;
      delay = delay.saturating_mul(2);
    }
    Self::connect(socket_path).await
  }

  #[must_use]
  pub fn protocol(&self) -> &DaemonProtocolInfo {
    &self.protocol
  }

  pub fn supports_server_capability(&self, capability: &str) -> bool {
    self
      .hello
      .get("serverCapabilities")
      .and_then(Value::as_array)
      .is_some_and(|capabilities| {
        capabilities
          .iter()
          .any(|entry| entry.as_str() == Some(capability))
      })
  }

  #[must_use]
  pub fn hello(&self) -> &Value {
    &self.hello
  }

  #[must_use]
  pub fn daemon_build(&self) -> crate::daemon_build::Build<'_> {
    let this = crate::daemon_build::Build::THIS;
    let version = self.hello.get("appVersion").and_then(Value::as_str);
    let id = self
      .hello
      .get("runtime")
      .and_then(|runtime| runtime.get("buildId"))
      .and_then(Value::as_str);
    if id.is_none() && version.is_none_or(|version| version == this.version) {
      return this;
    }
    crate::daemon_build::Build {
      version: version.unwrap_or_default(),
      id: id.unwrap_or_default(),
    }
  }

  /// # Errors
  pub async fn request(&self, command: DaemonCommand) -> Result<DaemonResponse> {
    let timeout_ms = request_timeout(&command);
    self.request_with_timeout(command, timeout_ms).await
  }

  /// # Errors
  pub async fn request_with_timeout(
    &self,
    command: DaemonCommand,
    timeout_ms: u64,
  ) -> Result<DaemonResponse> {
    let Some((link, payload, kind)) = self.direct_route(&command) else {
      return self.request_supervisor(command, timeout_ms).await;
    };
    let id = self.request_id(&link.connection.request_prefix);
    let Some(reply) = self.queue_direct(&link, &id, kind, &payload) else {
      self.direct.drop_link(&link);
      return self.request_supervisor(command, timeout_ms).await;
    };
    reply
      .wait(timeout_ms, &link.socket_path, link.connection.peer)
      .await
  }

  /// # Errors
  pub async fn request_ok_via_supervisor(&self, command: DaemonCommand) -> Result<Value> {
    let name = command.wire_name();
    let response = self
      .request_supervisor(command, DEFAULT_REQUEST_TIMEOUT_MS)
      .await?;
    response_data_or_error(name, response)
  }

  fn request_id(&self, prefix: &str) -> String {
    let sequence = self.next_request_id.fetch_add(1, Ordering::SeqCst) + 1;
    format!("{prefix}{sequence}")
  }

  async fn request_supervisor(
    &self,
    command: DaemonCommand,
    timeout_ms: u64,
  ) -> Result<DaemonResponse> {
    let id = self.request_id(SUPERVISOR_REQUEST_PREFIX);
    self
      .request_supervisor_with_id(command, &id, timeout_ms)
      .await
  }

  fn dead_reader_error(&self) -> anyhow::Error {
    anyhow!(ConnectionClosed {
      peer: self.connection.peer,
      message: format!(
        "the daemon connection is closed. Socket: {}.",
        self.socket_path.display()
      )
      .into(),
    })
  }

  /// # Errors
  /// # Panics
  pub async fn request_supervisor_with_id(
    &self,
    command: DaemonCommand,
    id: &str,
    timeout_ms: u64,
  ) -> Result<DaemonResponse> {
    if self.connection.is_closed() {
      return Err(self.dead_reader_error());
    }
    let envelope = DaemonCommandEnvelope {
      frame_type: DaemonCommandFrameType::Command,
      id: id.to_owned(),
      protocol: self.protocol.clone(),
      client_id: Some(self.client_id.clone()),
      command,
    };
    let line = serde_json::to_string(&envelope)?;
    let reply = PendingRequest {
      shared: &self.shared,
      id,
      reply: self.shared.register(envelope.id),
    };
    if self.connection.is_closed() {
      return Err(self.dead_reader_error());
    }
    self.writer.send(line).map_err(|_| ConnectionClosed {
      peer: self.connection.peer,
      message: "the daemon connection is closed".into(),
    })?;
    reply
      .wait(timeout_ms, self.socket_path.display(), self.connection.peer)
      .await
  }

  /// # Errors
  pub async fn request_ok(&self, command: DaemonCommand) -> Result<Value> {
    let timeout_ms = request_timeout(&command);
    self.request_ok_with_timeout(command, timeout_ms).await
  }

  /// # Errors
  pub async fn request_ok_with_timeout(
    &self,
    command: DaemonCommand,
    timeout_ms: u64,
  ) -> Result<Value> {
    let name = command.wire_name();
    let response = self.request_with_timeout(command, timeout_ms).await?;
    response_data_or_error(name, response)
  }

  async fn request_typed<T: serde::de::DeserializeOwned>(
    &self,
    command: DaemonCommand,
  ) -> Result<T> {
    let name = command.wire_name();
    let data = response_data_or_error(name, self.request(command).await?)?;
    serde_json::from_value(data).with_context(|| format!("read the {name} answer"))
  }

  fn direct_route(
    &self,
    command: &DaemonCommand,
  ) -> Option<(Arc<DirectLink>, Value, &'static str)> {
    let link = self.direct.live_link()?;
    let kind = command.wire_name();
    if !is_session_plane_daemon_command(kind) {
      return None;
    }
    let mut payload = serde_json::to_value(command).ok()?;
    if payload.get("activeSessionId").and_then(Value::as_str) != Some(&link.active_session_id) {
      return None;
    }
    payload["clientId"] = Value::String(self.client_id.clone());
    if matches!(command, DaemonCommand::Attach { .. }) {
      payload["capabilities"] = serde_json::json!(crate::saved_sessions::ATTACH_CAPABILITIES);
    }
    Some((link, payload, kind))
  }

  fn queue_direct<'a>(
    &'a self,
    link: &DirectLink,
    id: &'a str,
    kind: &str,
    payload: &Value,
  ) -> Option<PendingRequest<'a>> {
    let frame = crate::direct_transport::command_frame(
      id,
      kind,
      &serde_json::to_vec(payload).unwrap_or_default(),
    )
    .ok()?;
    let reply = PendingRequest {
      shared: &self.shared,
      id,
      reply: self.shared.register(id.to_owned()),
    };
    if !link.send(frame) {
      return None;
    }
    Some(reply)
  }

  #[must_use]
  pub fn direct_session_id(&self) -> Option<String> {
    self
      .direct
      .live_link()
      .map(|link| link.active_session_id.clone())
  }

  pub fn drop_direct(&self) {
    self.direct.set_link(/*link*/ None);
  }

  /// # Errors
  pub async fn upgrade_direct(&self, active_session_id: &str) -> Result<bool> {
    if !self.supports_server_capability(DIRECT_PEER_TRANSPORT_CAPABILITY) {
      return Ok(false);
    }
    if self
      .direct
      .live_link()
      .is_some_and(|link| link.active_session_id == active_session_id)
    {
      return Ok(true);
    }
    self.drop_direct();
    let Ok(data) = self
      .request_ok_with_timeout(
        DaemonCommand::GetDirectWorkerTransport {
          id: None,
          active_session_id: active_session_id.to_string(),
          rest: Map::default(),
        },
        TICKET_TIMEOUT_MS,
      )
      .await
    else {
      return Ok(false);
    };
    let Ok(ticket) = read_session_transport_ticket(&data, active_session_id) else {
      return Ok(false);
    };
    let Some(event_tx) = self.direct.event_sender() else {
      return Ok(false);
    };
    let Ok(link) = connect_direct(ticket, Arc::clone(&self.shared), event_tx).await else {
      return Ok(false);
    };
    Ok(self.direct.set_link(Some(link)))
  }

  pub fn close(&self) {
    self.direct.take_event_sender();
    self.drop_direct();
    self.connection.close();
  }
}

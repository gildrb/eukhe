use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_core::session::submission::hosted::{HostedMessage, PromptDisposition};
use eukhe_types::daemon::{
  DaemonCommand, DaemonCommandEnvelope, DaemonCommandFrameType, DaemonErrorInfo,
  DaemonProtocolInfo, DaemonResponse, DaemonSessionLifecycle, DAEMON_PROTOCOL_NAME,
  DAEMON_PROTOCOL_VERSION,
};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, Mutex};

use super::auth::{self, TerminalLogin};
use super::jsonrpc::{self, Incoming};
use super::meta::{self, EukheEventPhase, EukheOutcome, EukheSessionMeta};
use super::permission::{self, EditorRequests};
use super::producer::{self, UpdateProducer};
use super::types;
use super::wire_config::{handle_set_config_option, refresh_wire_config, HostedConfig};
use super::wire_events::{self, WireMappingState};

pub(super) mod error;
mod extensions;
mod run_report;
mod sessions;
mod stop;

use error::{AcpRefusal, DaemonCommandError, DaemonLinkError};
pub use sessions::SavedSessionTarget;
use sessions::{Connection, DaemonSession, StartKind};

use stop::{cancel_order, handle_session_close, run_cancel_stop, teardown, wait_for_session_close};

const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

enum LinkFrame {
  Event(Value),
  Binding(Value),
  Response(DaemonResponse),
  HeartbeatsChanged,
  EditorPermission(Value),
}

pub(crate) struct DaemonLink {
  writer: mpsc::UnboundedSender<String>,
  pending: Arc<std::sync::Mutex<HashMap<String, oneshot::Sender<DaemonResponse>>>>,
  closed: Arc<std::sync::atomic::AtomicBool>,
  frames: Mutex<mpsc::UnboundedReceiver<LinkFrame>>,
  protocol_version: u64,
  next_request_id: std::sync::atomic::AtomicU64,
}

fn command_data(response: DaemonResponse) -> Result<Value, DaemonCommandError> {
  if response.success {
    Ok(response.data.unwrap_or(Value::Null))
  } else {
    Err(DaemonCommandError::Refused {
      message: response.error,
    })
  }
}

impl DaemonLink {
  async fn connect(socket_path: &Path) -> Result<Self, DaemonLinkError> {
    let stream = tokio::time::timeout(
      std::time::Duration::from_secs(3),
      eukhe_platform::transport::connect_transport(
        socket_path,
        eukhe_bend::rules::server_peer::PEER_RULES,
      ),
    )
    .await
    .map_err(|_| DaemonLinkError::ConnectTimeout)?
    .map_err(DaemonLinkError::Connect)?;
    let (reader_half, writer_half) = stream.split();
    let (line_tx, mut line_rx) = mpsc::unbounded_channel::<String>();
    let (frame_tx, frame_rx) = mpsc::unbounded_channel::<LinkFrame>();
    let (hello_tx, hello_rx) = oneshot::channel::<Value>();
    let pending: Arc<std::sync::Mutex<HashMap<String, oneshot::Sender<DaemonResponse>>>> =
      Arc::new(std::sync::Mutex::new(HashMap::new()));
    let closed: Arc<std::sync::atomic::AtomicBool> =
      Arc::new(std::sync::atomic::AtomicBool::new(false));

    tokio::spawn(async move {
      let mut writer = writer_half;
      while let Some(line) = line_rx.recv().await {
        let mut payload = line.into_bytes();
        payload.push(b'\n');
        if writer.write_all(&payload).await.is_err() {
          break;
        }
      }
      let _ = writer.shutdown().await;
    });
    tokio::spawn(async move {
      let mut reader = BufReader::new(reader_half);
      let mut line = String::new();
      let mut hello_tx = Some(hello_tx);
      loop {
        line.clear();
        match reader.read_line(&mut line).await {
          Ok(0) | Err(_) => break,
          Ok(_) => {}
        }
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
          continue;
        };
        match value
          .get("type")
          .and_then(Value::as_str)
          .unwrap_or_default()
        {
          "daemon_hello" => {
            if let Some(tx) = hello_tx.take() {
              let _ = tx.send(value);
            }
          }
          "response" => {
            let Ok(response) = serde_json::from_value::<DaemonResponse>(value) else {
              continue;
            };
            let _ = frame_tx.send(LinkFrame::Response(response));
          }
          "session_event" => {
            let _ = frame_tx.send(LinkFrame::Event(value));
          }
          "session_binding" => {
            let _ = frame_tx.send(LinkFrame::Binding(value));
          }
          "heartbeats_changed" => {
            let _ = frame_tx.send(LinkFrame::HeartbeatsChanged);
          }
          permission::FRAME => {
            let _ = frame_tx.send(LinkFrame::EditorPermission(value));
          }
          _ => {}
        }
      }
    });

    let Ok(hello) = tokio::time::timeout(std::time::Duration::from_secs(3), hello_rx)
      .await
      .map_err(|_| DaemonLinkError::HandshakeTimeout)?
    else {
      return Err(::core::convert::Into::into(
        DaemonLinkError::HandshakeClosed,
      ));
    };
    let protocol = hello
      .get("protocol")
      .cloned()
      .and_then(|p| serde_json::from_value::<DaemonProtocolInfo>(p).ok())
      .unwrap_or_else(|| DaemonProtocolInfo {
        name: DAEMON_PROTOCOL_NAME.to_string(),
        version: DAEMON_PROTOCOL_VERSION,
      });
    let version = protocol.version.min(DAEMON_PROTOCOL_VERSION);
    Ok(DaemonLink {
      writer: line_tx,
      pending,
      closed,
      frames: Mutex::new(frame_rx),
      protocol_version: version,
      next_request_id: std::sync::atomic::AtomicU64::new(0),
    })
  }

  pub(crate) async fn request(
    &self,
    command: DaemonCommand,
  ) -> Result<DaemonResponse, DaemonLinkError> {
    self.exchange(command, Some(REQUEST_TIMEOUT)).await
  }

  async fn request_data(&self, command: DaemonCommand) -> Result<Value, DaemonCommandError> {
    command_data(self.request(command).await?)
  }

  pub(crate) async fn request_ok(&self, command: DaemonCommand) -> Result<(), DaemonCommandError> {
    self.request_data(command).await.map(drop)
  }

  async fn request_until_close(
    &self,
    command: DaemonCommand,
  ) -> Result<DaemonResponse, DaemonLinkError> {
    self.exchange(command, None).await
  }

  async fn exchange(
    &self,
    command: DaemonCommand,
    timeout: Option<std::time::Duration>,
  ) -> Result<DaemonResponse, DaemonLinkError> {
    use std::sync::atomic::Ordering;
    let id = format!(
      "acp-{}",
      self.next_request_id.fetch_add(1, Ordering::SeqCst) + 1
    );
    let envelope = DaemonCommandEnvelope {
      frame_type: DaemonCommandFrameType::Command,
      id: id.clone(),
      protocol: DaemonProtocolInfo {
        name: DAEMON_PROTOCOL_NAME.to_string(),
        version: self.protocol_version,
      },
      client_id: Some(format!("acp:{}", std::process::id())),
      command,
    };
    let line = serde_json::to_string(&envelope).map_err(DaemonLinkError::Encode)?;
    let (tx, rx) = oneshot::channel::<DaemonResponse>();
    self.pending.lock().unwrap().insert(id.clone(), tx);
    if self.closed.load(Ordering::SeqCst) || self.writer.send(line).is_err() {
      self.pending.lock().unwrap().remove(&id);
      return Err(DaemonLinkError::Closed);
    }
    if let Some(timeout) = timeout {
      tokio::time::timeout(timeout, rx).await.map_err(|_| {
        self.pending.lock().unwrap().remove(&id);
        DaemonLinkError::ResponseTimeout
      })?
    } else {
      rx.await
    }
    .map_err(|_| DaemonLinkError::ClosedMidRequest)
  }
}

#[derive(Clone)]
pub struct DaemonAcpOptions {
  pub socket_path: PathBuf,
  pub product_version: String,
  pub cwd: PathBuf,
  pub cwd_from_flag: bool,
  pub create_config: Value,
  pub storage: SessionStorage,
  pub first_session: Option<SavedSessionTarget>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStorage {
  Saved,
  Memory,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptOutput {
  AwaitingInput,
  Current,
  Superseded,
}

pub(crate) struct HostedSession {
  pub(crate) acp_session_id: String,
  pub(crate) daemon_active_session_id: String,
  pending_worker: Option<String>,
  session_file: Option<String>,
  lifecycle: DaemonSessionLifecycle,
  cwd: PathBuf,
  pub(crate) producer: Arc<UpdateProducer>,
  pub(crate) config: Arc<HostedConfig>,
  input_pause_key: Option<String>,
  input_pause_id: Option<String>,
  turn: TurnState,
  prompt_done: Option<oneshot::Receiver<()>>,
  output: PromptOutput,
  assistant_stop_reason: Option<eukhe_types::ai::StopReason>,
  turn_answer: Option<String>,
  mapping: WireMappingState,
  pub(crate) editor_unsupported: bool,
}

impl HostedSession {
  fn new(
    daemon: DaemonSession,
    producer: Arc<UpdateProducer>,
    config: Arc<HostedConfig>,
    mapping: WireMappingState,
  ) -> HostedSession {
    HostedSession {
      acp_session_id: daemon.session_id,
      daemon_active_session_id: daemon.active_session_id,
      pending_worker: None,
      session_file: daemon.session_file,
      lifecycle: daemon.lifecycle,
      cwd: daemon.cwd,
      producer,
      config,
      input_pause_key: None,
      input_pause_id: None,
      turn: TurnState::Idle,
      prompt_done: None,
      output: PromptOutput::AwaitingInput,
      assistant_stop_reason: None,
      turn_answer: None,
      mapping,
      editor_unsupported: false,
    }
  }

  fn is(&self, acp_session_id: &str) -> bool {
    self.acp_session_id == acp_session_id
  }

  fn note_binding(&mut self, frame: &Value) {
    let Some(file) = self.session_file.as_deref() else {
      return;
    };
    if frame["previousActiveSessionId"].as_str() == Some(self.daemon_active_session_id.as_str())
      && frame["sessionId"].as_str() == Some(self.acp_session_id.as_str())
      && frame["sessionFile"].as_str().is_some_and(|target| {
        target == file
          || crate::lease::canonical_session_path(Path::new(target))
            == crate::lease::canonical_session_path(Path::new(file))
      })
    {
      self.pending_worker = frame["activeSessionId"]
        .as_str()
        .filter(|id| !id.is_empty() && *id != self.daemon_active_session_id)
        .map(str::to_owned);
    }
  }

  fn accepts_worker(&self, worker: &str) -> bool {
    self.pending_worker.is_none() && self.daemon_active_session_id == worker
  }

  // A queued follow-up can observe the previous run finishing before the
  // worker places this input. Job and child notices are not new user inputs.
  fn accepts_event(&mut self, event: &Value, turn_id: u64) -> bool {
    let kind = event["type"].as_str();
    if !matches!(
      kind,
      Some(
        "message_start"
          | "message_update"
          | "message_end"
          | "tool_execution_start"
          | "tool_execution_update"
          | "tool_execution_end"
      )
    ) {
      return true;
    }
    let TurnState::Running { admission_id } = &self.turn else {
      return false;
    };
    if turn_id == 0 {
      return false;
    }
    if kind == Some("message_end")
      && event["message"]["role"] == "user"
      && event["message"]["childReport"] != true
    {
      if self.output == PromptOutput::AwaitingInput
        && event["message"]["admissionId"].as_str() == Some(admission_id.as_str())
      {
        self.output = PromptOutput::Current;
      } else if self.output == PromptOutput::Current {
        self.output = PromptOutput::Superseded;
      }
      return false;
    }
    if self.output != PromptOutput::Current {
      return false;
    }
    if let Some(stop) = wire_events::assistant_stop(event) {
      self.assistant_stop_reason = stop.stop_reason;
      if let Some(answer) = stop.answer {
        self.turn_answer = Some(answer);
      }
    }
    true
  }

  fn daemon_session(&self) -> DaemonSession {
    DaemonSession {
      active_session_id: self.daemon_active_session_id.clone(),
      session_id: self.acp_session_id.clone(),
      session_file: self.session_file.clone(),
      lifecycle: self.lifecycle,
      cwd: self.cwd.clone(),
    }
  }
}

#[derive(Default)]
enum TurnState {
  #[default]
  Idle,
  Running {
    admission_id: String,
  },
  Cancelling {
    admission_id: Option<String>,
    cancel_task: Option<tokio::sync::watch::Receiver<bool>>,
  },
  StopFailed {
    error: Arc<DaemonCommandError>,
    admission_id: Option<String>,
  },
  Cancelled {
    admission_id: String,
  },
}

impl TurnState {
  fn arm_cancel(
    self,
    cancel_task: tokio::sync::watch::Receiver<bool>,
  ) -> Result<(Self, Option<String>), Self> {
    match self {
      Self::Idle | Self::Cancelling { .. } => Err(self),
      Self::Running { admission_id } | Self::Cancelled { admission_id } => {
        let admission_id = Some(admission_id);
        Ok((
          Self::Cancelling {
            admission_id: admission_id.clone(),
            cancel_task: Some(cancel_task),
          },
          admission_id,
        ))
      }
      Self::StopFailed { admission_id, .. } => Ok((
        Self::Cancelling {
          admission_id: admission_id.clone(),
          cancel_task: Some(cancel_task),
        },
        admission_id,
      )),
    }
  }

  fn closing(self) -> (Self, Option<String>) {
    match self {
      Self::Idle => (
        Self::Cancelling {
          admission_id: None,
          cancel_task: None,
        },
        None,
      ),
      Self::Running { admission_id } | Self::Cancelled { admission_id } => {
        let admission_id = Some(admission_id);
        (
          Self::Cancelling {
            admission_id: admission_id.clone(),
            cancel_task: None,
          },
          admission_id,
        )
      }
      Self::StopFailed { admission_id, .. } => (
        Self::Cancelling {
          admission_id: admission_id.clone(),
          cancel_task: None,
        },
        admission_id,
      ),
      Self::Cancelling {
        admission_id,
        cancel_task,
      } => (
        Self::Cancelling {
          admission_id: admission_id.clone(),
          cancel_task,
        },
        admission_id,
      ),
    }
  }

  fn stopped(self, error: Option<Arc<DaemonCommandError>>) -> Self {
    match self {
      Self::Cancelling { admission_id, .. } => match error {
        Some(error) => Self::StopFailed {
          error,
          admission_id,
        },
        None => match admission_id {
          Some(admission_id) => Self::Cancelled { admission_id },
          None => Self::Idle,
        },
      },
      other => other,
    }
  }

  fn cancel_watch(&self) -> Option<tokio::sync::watch::Receiver<bool>> {
    match self {
      Self::Cancelling { cancel_task, .. } => cancel_task.clone(),
      Self::Idle | Self::Running { .. } | Self::StopFailed { .. } | Self::Cancelled { .. } => None,
    }
  }

  fn holds(&self, admission_id: &str) -> bool {
    match self {
      Self::Running {
        admission_id: current,
      }
      | Self::Cancelled {
        admission_id: current,
      }
      | Self::Cancelling {
        admission_id: Some(current),
        ..
      }
      | Self::StopFailed {
        admission_id: Some(current),
        ..
      } => current == admission_id,
      Self::Idle
      | Self::Cancelling {
        admission_id: None, ..
      }
      | Self::StopFailed {
        admission_id: None, ..
      } => false,
    }
  }

  fn release_turn(self, admission_id: &str) -> Self {
    match self {
      Self::Running {
        admission_id: current,
      }
      | Self::Cancelled {
        admission_id: current,
      } if current == admission_id => Self::Idle,
      Self::Cancelling {
        admission_id: Some(current),
        cancel_task,
      } if current == admission_id => Self::Cancelling {
        admission_id: None,
        cancel_task,
      },
      Self::StopFailed {
        error,
        admission_id: Some(current),
      } if current == admission_id => Self::StopFailed {
        error,
        admission_id: None,
      },
      other => other,
    }
  }

  fn is_live(&self, admission_id: &str) -> bool {
    match self {
      Self::Running {
        admission_id: current,
      } => current == admission_id,
      Self::Idle | Self::Cancelling { .. } | Self::StopFailed { .. } | Self::Cancelled { .. } => {
        false
      }
    }
  }

  fn is_busy(&self) -> bool {
    match self {
      Self::Idle
      | Self::StopFailed {
        admission_id: None, ..
      } => false,
      Self::Running { .. }
      | Self::Cancelling { .. }
      | Self::StopFailed {
        admission_id: Some(..),
        ..
      }
      | Self::Cancelled { .. } => true,
    }
  }

  fn held_admission(&self) -> Option<&str> {
    match self {
      Self::Running { admission_id }
      | Self::Cancelled { admission_id }
      | Self::Cancelling {
        admission_id: Some(admission_id),
        ..
      }
      | Self::StopFailed {
        admission_id: Some(admission_id),
        ..
      } => Some(admission_id),
      Self::Idle
      | Self::Cancelling {
        admission_id: None, ..
      }
      | Self::StopFailed {
        admission_id: None, ..
      } => None,
    }
  }
}

#[derive(Default)]
pub(crate) struct DaemonAcpState {
  pub(crate) session: Option<HostedSession>,
  pub(crate) session_new_in_flight: bool,
  pub(crate) session_close_done: Option<tokio::sync::watch::Receiver<bool>>,
  first_session: Option<SavedSessionTarget>,
  terminal_login: TerminalLogin,
  pub(crate) turn_lost: Arc<tokio::sync::Notify>,
}

impl DaemonAcpState {
  pub(crate) fn hosted(&self, acp_session_id: &str) -> Option<&HostedSession> {
    self
      .session
      .as_ref()
      .filter(|hosted| hosted.is(acp_session_id))
  }

  pub(crate) fn hosted_mut(&mut self, acp_session_id: &str) -> Option<&mut HostedSession> {
    self
      .session
      .as_mut()
      .filter(|hosted| hosted.is(acp_session_id))
  }

  pub(crate) fn take_hosted(&mut self, acp_session_id: &str) -> Option<HostedSession> {
    self.session.take_if(|hosted| hosted.is(acp_session_id))
  }
}

/// # Errors
/// # Panics
pub async fn run_daemon_attached_acp_mode(options: DaemonAcpOptions) -> anyhow::Result<i32> {
  let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
  let writer = tokio::spawn(async move {
    let mut stdout = tokio::io::stdout();
    while let Some(frame) = rx.recv().await {
      let Ok(mut line) = serde_json::to_string(&frame) else {
        continue;
      };
      line.push('\n');
      if stdout.write_all(line.as_bytes()).await.is_err() {
        break;
      }
      if stdout.flush().await.is_err() {
        break;
      }
    }
  });

  let link = Arc::new(DaemonLink::connect(&options.socket_path).await?);
  let state = Arc::new(Mutex::new(DaemonAcpState {
    first_session: options.first_session.clone(),
    ..DaemonAcpState::default()
  }));
  let editor_requests = Arc::new(EditorRequests::default());

  {
    let link = Arc::clone(&link);
    let state = Arc::clone(&state);
    let editor_requests = Arc::clone(&editor_requests);
    let sink = tx.downgrade();
    tokio::spawn(async move {
      let mut frames = link.frames.lock().await;
      while let Some(frame) = frames.recv().await {
        match frame {
          LinkFrame::Event(frame) => on_session_event(&frame, &link, &state).await,
          LinkFrame::Binding(frame) => {
            let mut guard = state.lock().await;
            if let Some(hosted) = guard.session.as_mut() {
              hosted.note_binding(&frame);
              if hosted.pending_worker.is_some() {
                guard.turn_lost.notify_waiters();
              }
            }
          }
          LinkFrame::Response(response) => {
            let id = response.id.clone().unwrap_or_default();
            if let Some(tx) = link.pending.lock().unwrap().remove(&id) {
              let _ = tx.send(response);
            }
          }
          LinkFrame::HeartbeatsChanged => {
            let guard = state.lock().await;
            if let Some(current) = guard.session.as_ref() {
              let _ = current
                .producer
                .publish(
                  &types::AcpSessionUpdate::SessionInfoUpdate {
                    meta: meta::eukhe_meta(&EukheSessionMeta {
                      heartbeats_changed: Some(true),
                      ..Default::default()
                    }),
                  },
                  0,
                  EukheEventPhase::Event,
                  None,
                )
                .await;
            }
          }
          LinkFrame::EditorPermission(frame) => {
            let Ok(frame) = serde_json::from_value::<permission::PermissionFrame>(frame) else {
              continue;
            };
            let asked = state
              .lock()
              .await
              .session
              .as_ref()
              .filter(|hosted| {
                !hosted.editor_unsupported && hosted.accepts_worker(&frame.active_session_id)
              })
              .map(|hosted| permission::Asked {
                acp_session_id: hosted.acp_session_id.clone(),
                params: permission::request_params(&hosted.acp_session_id, &frame.request),
              });
            tokio::spawn(permission::answer(
              Arc::clone(&link),
              Arc::clone(&state),
              Arc::clone(&editor_requests),
              sink.clone(),
              frame,
              asked,
            ));
          }
        }
      }
      link.closed.store(true, std::sync::atomic::Ordering::SeqCst);
      link.pending.lock().unwrap().clear();
    });
  }
  let connection = Arc::new(Connection {
    options,
    mcp_owner_id: uuid::Uuid::new_v4().to_string(),
  });

  let mut handlers = tokio::task::JoinSet::new();
  let mut stdin = BufReader::new(tokio::io::stdin());
  let mut input_line = String::new();
  loop {
    input_line.clear();
    match stdin.read_line(&mut input_line).await {
      Ok(0) | Err(_) => break,
      Ok(_) => {}
    }
    if input_line.trim().is_empty() {
      continue;
    }
    let incoming = match jsonrpc::parse_line(&input_line) {
      Ok(Incoming::Response { id, reply }) => {
        editor_requests.settle(&id, reply);
        continue;
      }
      Ok(incoming) => incoming,
      Err(error_response) => {
        let _ = tx.send(error_response);
        continue;
      }
    };
    if let Incoming::Request { id, params, .. } = &incoming {
      if let Err(error) = rebind_session(request_session_id(params), &link, &state).await {
        let _ = tx.send(super::internal_error(id, &error.to_string()));
        continue;
      }
    }
    match frame_order_prefix(incoming, &state).await {
      FrameOrder::Ignore => {}
      FrameOrder::Request { id, method, params } => {
        if let Some(kind) = StartKind::of_method(&method) {
          sessions::handle_session_start(kind, id, params, &link, &state, &connection, tx.clone())
            .await;
        } else {
          let link = Arc::clone(&link);
          let state = Arc::clone(&state);
          let connection = Arc::clone(&connection);
          let options_tx = tx.clone();
          tokio::spawn(async move {
            handle_request(id, method, params, &link, &state, &connection, options_tx).await;
          });
        }
      }
      FrameOrder::AdmitPrompt {
        id,
        params,
        admission_id,
        done,
      } => {
        let link = Arc::clone(&link);
        let state = Arc::clone(&state);
        let options_tx = tx.clone();
        handlers.spawn(async move {
          handle_session_prompt(id, params, admission_id, &link, &state, options_tx).await;
          let _ = done.send(());
        });
      }
      FrameOrder::Refused { id, refusal } => {
        let _ = tx.send(refusal_response(&id, &refusal));
      }
      FrameOrder::Close {
        id,
        session_id,
        done,
      } => {
        let link = Arc::clone(&link);
        let state = Arc::clone(&state);
        let connection = Arc::clone(&connection);
        let options_tx = tx.clone();
        tokio::spawn(async move {
          handle_session_close(id, session_id, &link, &state, options_tx, done, &connection).await;
        });
      }
      FrameOrder::Cancel(order) => {
        let link = Arc::clone(&link);
        let state = Arc::clone(&state);
        tokio::spawn(async move {
          let order = match order {
            CancelOrder::WaitForClose {
              session_id,
              producer,
            } => {
              wait_for_session_close(&state).await;
              stop::retry_cancel(&session_id, &producer, &mut *state.lock().await)
            }
            other => other,
          };
          if let CancelOrder::Armed(stop) = order {
            run_cancel_stop(stop, &link, &state).await;
          }
        });
      }
    }
    while handlers.try_join_next().is_some() {}
  }

  editor_requests.close();
  handlers.shutdown().await;
  wait_for_session_close(&state).await;
  teardown(&link, &state, &connection).await;
  drop(tx);
  let _ = writer.await;
  Ok(0)
}

// A binding notice redirects the subscription, not the worker's attachment.
// Pin the durable identity again before accepting events from its successor.
async fn rebind_session(
  session_id: &str,
  link: &DaemonLink,
  state: &Mutex<DaemonAcpState>,
) -> Result<(), DaemonCommandError> {
  let replacement = {
    let guard = state.lock().await;
    let Some(hosted) = guard.hosted(session_id) else {
      return Ok(());
    };
    let Some(worker) = &hosted.pending_worker else {
      return Ok(());
    };
    if guard.session_close_done.is_some() || hosted.turn.is_busy() {
      return Ok(());
    }
    DaemonSession {
      active_session_id: worker.clone(),
      ..hosted.daemon_session()
    }
  };
  sessions::attach(link, &replacement).await?;
  let mut guard = state.lock().await;
  let Some(hosted) = guard
    .hosted_mut(session_id)
    .filter(|hosted| hosted.pending_worker.as_ref() == Some(&replacement.active_session_id))
  else {
    return Err(DaemonCommandError::UnknownSession {
      session_id: session_id.to_string(),
    });
  };
  hosted.daemon_active_session_id = replacement.active_session_id;
  hosted.pending_worker = None;
  Ok(())
}

async fn on_session_event(
  frame: &Value,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
) {
  let event = frame.get("event").unwrap_or(&Value::Null);
  let (config, producer, daemon_session_id) = {
    let mut guard = state.lock().await;
    let Some(current) = guard.session.as_mut().filter(|hosted| {
      frame["activeSessionId"]
        .as_str()
        .is_some_and(|worker| hosted.accepts_worker(worker))
    }) else {
      return;
    };
    let turn_id = current.producer.active_prompt_turn().await;
    if !current.accepts_event(event, turn_id) {
      return;
    }
    for update in wire_events::wire_updates(event, &mut current.mapping) {
      let _ = current
        .producer
        .publish(&update, turn_id, EukheEventPhase::Event, None)
        .await;
    }
    if !matches!(
      event["type"].as_str(),
      Some("agent_end" | "auto_retry_start" | "auto_retry_end")
    ) {
      return;
    }
    (
      Arc::clone(&current.config),
      Arc::clone(&current.producer),
      current.daemon_active_session_id.clone(),
    )
  };
  let link = Arc::clone(link);
  tokio::spawn(async move {
    let _guard = config.queue.lock().await;
    let _ = refresh_wire_config(&link, &daemon_session_id, &config, &producer).await;
  });
}

fn refusal_response(id: &Value, refusal: &AcpRefusal) -> Value {
  match refusal {
    AcpRefusal::UnknownSession { session_id } => jsonrpc::session_not_found(id, session_id),
    AcpRefusal::Closing { .. }
    | AcpRefusal::AlreadyClosing { .. }
    | AcpRefusal::Cancelling { .. }
    | AcpRefusal::StopFailed { .. }
    | AcpRefusal::TurnRunning => super::internal_error(id, &refusal.to_string()),
  }
}

enum FrameOrder {
  Ignore,
  Request {
    id: Value,
    method: String,
    params: Value,
  },
  AdmitPrompt {
    id: Value,
    params: Value,
    admission_id: String,
    done: oneshot::Sender<()>,
  },
  Refused {
    id: Value,
    refusal: AcpRefusal,
  },
  Close {
    id: Value,
    session_id: String,
    done: tokio::sync::watch::Sender<bool>,
  },
  Cancel(CancelOrder),
}

enum CancelOrder {
  None,
  Armed(CancelStop),
  WaitForClose {
    session_id: String,
    producer: Arc<UpdateProducer>,
  },
}

struct CancelStop {
  acp_session_id: String,
  daemon_session_id: String,
  admission_id: Option<String>,
  done: tokio::sync::watch::Sender<bool>,
}

fn request_session_id(params: &Value) -> &str {
  params
    .get("sessionId")
    .and_then(Value::as_str)
    .unwrap_or_default()
}

async fn frame_order_prefix(incoming: Incoming, state: &Arc<Mutex<DaemonAcpState>>) -> FrameOrder {
  match incoming {
    Incoming::Request { id, method, params } if method == "session/prompt" => {
      match admit_prompt(&params, state).await {
        Ok((admission_id, done)) => FrameOrder::AdmitPrompt {
          id,
          params,
          admission_id,
          done,
        },
        Err(refusal) => FrameOrder::Refused { id, refusal },
      }
    }
    Incoming::Request { id, method, params } if method == "session/close" => {
      let session_id = request_session_id(&params).to_string();
      let (done_tx, done_rx) = tokio::sync::watch::channel(false);
      let mut guard = state.lock().await;
      if guard.hosted(&session_id).is_none() {
        return FrameOrder::Refused {
          id,
          refusal: AcpRefusal::UnknownSession { session_id },
        };
      }
      if guard.session_close_done.is_some() {
        return FrameOrder::Refused {
          id,
          refusal: AcpRefusal::AlreadyClosing { session_id },
        };
      }
      guard.session_close_done = Some(done_rx);
      FrameOrder::Close {
        id,
        session_id,
        done: done_tx,
      }
    }
    Incoming::Notification { method, params } if method == "session/cancel" => {
      FrameOrder::Cancel(cancel_order(&params, state).await)
    }
    Incoming::Request { id, method, params } => FrameOrder::Request { id, method, params },
    Incoming::Notification { .. } | Incoming::Response { .. } => FrameOrder::Ignore,
  }
}

async fn admit_prompt(
  params: &Value,
  state: &Arc<Mutex<DaemonAcpState>>,
) -> Result<(String, oneshot::Sender<()>), AcpRefusal> {
  let session_id = request_session_id(params);
  let mut guard = state.lock().await;
  let session_closing = guard.session_close_done.is_some();
  let Some(hosted) = guard.hosted_mut(session_id) else {
    return Err(AcpRefusal::UnknownSession {
      session_id: session_id.to_string(),
    });
  };
  if session_closing {
    return Err(AcpRefusal::Closing {
      session_id: session_id.to_string(),
    });
  }
  match &hosted.turn {
    TurnState::Cancelling { .. } => {
      return Err(AcpRefusal::Cancelling {
        session_id: session_id.to_string(),
      });
    }
    TurnState::StopFailed { error, .. } => {
      return Err(AcpRefusal::StopFailed {
        source: Arc::clone(error),
      });
    }
    TurnState::Running { .. } | TurnState::Cancelled { .. } => {
      return Err(AcpRefusal::TurnRunning);
    }
    TurnState::Idle => {}
  }
  let admission_id = crate::prompt_admission::new_acp_admission();
  hosted.output = PromptOutput::AwaitingInput;
  hosted.assistant_stop_reason = None;
  hosted.turn_answer = None;
  hosted.turn = TurnState::Running {
    admission_id: admission_id.clone(),
  };
  let (done, prompt_done) = oneshot::channel();
  hosted.prompt_done = Some(prompt_done);
  Ok((admission_id, done))
}

async fn handle_request(
  id: Value,
  method: String,
  params: Value,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
  connection: &Arc<Connection>,
  tx: producer::FrameSink,
) {
  if method.starts_with(extensions::PREFIX) {
    handle_extension(id, &method, &params, link, state, tx).await;
    return;
  }
  match method.as_str() {
    "initialize" => {
      handle_initialize(&id, &params, state, connection, &tx).await;
    }
    "authenticate" => {
      sessions::handle_authenticate(id, params, link, state, connection, tx).await;
    }
    "session/list" => {
      sessions::handle_session_list(id, params, link, connection, tx).await;
    }
    "session/delete" => {
      sessions::handle_session_delete(id, params, link, state, connection, tx).await;
    }
    "session/set_config_option" => {
      handle_set_config_option(id, params, link, state, tx).await;
    }
    other => {
      let _ = tx.send(jsonrpc::method_not_found(&id, other));
    }
  }
}

async fn handle_extension(
  id: Value,
  method: &str,
  params: &Value,
  link: &DaemonLink,
  state: &Arc<Mutex<DaemonAcpState>>,
  tx: producer::FrameSink,
) {
  let extension = match extensions::parse(method, params) {
    Ok(extension) => extension,
    Err(error) => {
      let _ = tx.send(extensions::error_response(&id, method, &error));
      return;
    }
  };
  let session_id = request_session_id(params);
  let config = state
    .lock()
    .await
    .hosted(session_id)
    .map(|hosted| Arc::clone(&hosted.config));
  let Some(config) = config else {
    let _ = tx.send(jsonrpc::session_not_found(&id, session_id));
    return;
  };
  let _queue = config.queue.lock().await;
  let daemon_session_id = {
    let guard = state.lock().await;
    guard
      .hosted(session_id)
      .filter(|hosted| {
        guard.session_close_done.is_none()
          && hosted.pending_worker.is_none()
          && Arc::ptr_eq(&config, &hosted.config)
      })
      .map(|hosted| hosted.daemon_active_session_id.clone())
  };
  let Some(daemon_session_id) = daemon_session_id else {
    let _ = tx.send(jsonrpc::session_not_found(&id, session_id));
    return;
  };
  let reply = (extensions::run(link, &daemon_session_id, extension).await).map_or_else(
    |error| extensions::error_response(&id, method, &error),
    |result| jsonrpc::response(&id, &result),
  );
  let _ = tx.send(reply);
}

async fn handle_initialize(
  id: &Value,
  params: &Value,
  state: &Arc<Mutex<DaemonAcpState>>,
  connection: &Connection,
  tx: &producer::FrameSink,
) {
  if let Err(error_response) = validate_initialize(id, params) {
    let _ = tx.send(error_response);
    return;
  }
  let terminal = TerminalLogin::of_initialize(params);
  state.lock().await.terminal_login = terminal;
  let result = serde_json::to_value(types::initialize_result(
    &connection.options.product_version,
    auth::auth_methods(terminal),
  ))
  .expect("serializes");
  let _ = tx.send(jsonrpc::response(id, &result));
}

fn validate_initialize(id: &Value, params: &Value) -> std::result::Result<(), Value> {
  let field_error = |received: &str| {
    jsonrpc::error_response(
      id,
      jsonrpc::INVALID_PARAMS,
      "Invalid params",
      Some(&json!({
          "_errors": [],
          "protocolVersion": {
              "_errors": [format!("Invalid input: expected number, received {received}")]
          },
      })),
    )
  };
  match params.get("protocolVersion") {
    None => Err(field_error("undefined")),
    Some(value) if value.is_number() => Ok(()),
    Some(Value::String(_)) => Err(field_error("string")),
    Some(Value::Bool(_)) => Err(field_error("boolean")),
    Some(Value::Null) => Err(field_error("null")),
    Some(_) => Err(field_error("object")),
  }
}

async fn handle_session_prompt(
  id: Value,
  params: Value,
  admission_id: String,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
  tx: producer::FrameSink,
) {
  let params = types::PromptParams::parse(&params);
  let hosted = {
    let guard = state.lock().await;
    guard.hosted(&params.session_id).map(|hosted| {
      (
        Arc::clone(&hosted.producer),
        hosted.daemon_active_session_id.clone(),
      )
    })
  };
  let reply = match (types::AdmittedPrompt::parse(&params.prompt), hosted) {
    (Err(error), _) => jsonrpc::invalid_params(&id, &error.to_string()),
    (Ok(_), None) => stop_response(&id, types::AcpStopReason::Cancelled),
    (Ok(admitted), Some((producer, daemon_session_id))) => {
      let before = run_report::effects_before(link, &daemon_session_id).await;
      let turn_id = producer.begin_prompt().await;
      let turn = PromptTurn {
        producer,
        daemon_session_id,
        turn_id,
      };
      let reply = prompt_turn(id, admitted, &turn, &admission_id, link, state).await;
      let answer = state
        .lock()
        .await
        .hosted_mut(&params.session_id)
        .and_then(|hosted| hosted.turn_answer.take());
      let report = run_report::report(
        link,
        run_report::Turn {
          acp_session_id: &params.session_id,
          daemon_session_id: &turn.daemon_session_id,
          turn_id,
          reply: &reply,
          answer,
          before,
        },
      )
      .await;
      let _ = tx.send(report);
      reply
    }
  };
  release_turn_slot(state, &admission_id).await;
  let _ = tx.send(reply);
}

struct PromptTurn {
  producer: Arc<UpdateProducer>,
  daemon_session_id: String,
  turn_id: u64,
}

async fn release_turn_slot(state: &Arc<Mutex<DaemonAcpState>>, admission_id: &str) {
  let cancel_task = {
    let guard = state.lock().await;
    let Some(hosted) = guard.session.as_ref() else {
      return;
    };
    if !hosted.turn.holds(admission_id) {
      return;
    }
    hosted.turn.cancel_watch()
  };
  if let Some(mut cancel_task) = cancel_task {
    let _ = cancel_task.changed().await;
  }
  if let Some(hosted) = state.lock().await.session.as_mut() {
    let turn = std::mem::replace(&mut hosted.turn, TurnState::Idle);
    hosted.turn = turn.release_turn(admission_id);
  }
}

fn turn_cancelled(state: &DaemonAcpState, admission_id: &str) -> bool {
  !state
    .session
    .as_ref()
    .is_some_and(|hosted| hosted.pending_worker.is_none() && hosted.turn.is_live(admission_id))
}

fn stop_response(id: &Value, stop_reason: types::AcpStopReason) -> Value {
  jsonrpc::response(
    id,
    &serde_json::to_value(types::AcpStopReasonResponse { stop_reason }).expect("serializes"),
  )
}

async fn cancelled_reply(id: &Value, producer: &Arc<UpdateProducer>, turn_id: u64) -> Value {
  producer.finish_prompt(turn_id).await;
  stop_response(id, types::AcpStopReason::Cancelled)
}

enum TurnFailure {
  Cancelled,
  RunFailed(String),
  LifecycleFailed(String),
}

async fn prompt_turn(
  id: Value,
  admitted: types::AdmittedPrompt,
  turn: &PromptTurn,
  admission_id: &str,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
) -> Value {
  let turn_id = turn.turn_id;
  let reply = prompt_turn_reply(&id, admitted, turn, turn_id, admission_id, link, state).await;
  match reply {
    Ok(reply) => reply,
    Err(TurnFailure::Cancelled) => cancelled_reply(&id, &turn.producer, turn_id).await,
    Err(TurnFailure::RunFailed(error)) => failed_turn(&id, &turn.producer, turn_id, &error).await,
    Err(TurnFailure::LifecycleFailed(error)) => {
      lifecycle_failure(&id, &turn.producer, turn_id, &error).await
    }
  }
}

async fn prompt_turn_reply(
  id: &Value,
  admitted: types::AdmittedPrompt,
  turn: &PromptTurn,
  turn_id: u64,
  admission_id: &str,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
) -> Result<Value, TurnFailure> {
  let producer = &turn.producer;
  let hosted_daemon_session_id = turn.daemon_session_id.clone();
  if turn_cancelled(&*state.lock().await, admission_id) {
    return Err(TurnFailure::Cancelled);
  }
  let expects_input = !admitted.images.is_empty()
    || HostedMessage::new(&admitted.text, &[]).is_some_and(|message| {
      matches!(
        PromptDisposition::classify(&message, false, None),
        PromptDisposition::Input(_)
      )
    });
  let prompt = DaemonCommand::PromptAndWait {
    id: None,
    active_session_id: hosted_daemon_session_id.clone(),
    message: admitted.text,
    input: eukhe_types::daemon::PromptInput {
      content: None,
      images: (!admitted.images.is_empty()).then(|| {
        json!(admitted
          .images
          .into_iter()
          .map(|image| json!({ "type": "image", "data": image.data, "mimeType": image.mime_type }))
          .collect::<Vec<_>>())
      }),
      streaming_behavior: Some(eukhe_types::daemon::StreamingBehavior::FollowUp),
      queue_if_busy: Some(true),
      expand_prompt_templates: None,
      source: None,
      agent_message_id: None,
      custom_message: None,
      queue_key: None,
      prefix_messages: None,
      admission_id: Some(admission_id.to_string()),
      rlm_notice_nonce: None,
      reply_to: None,
    },
    rest: Map::from_iter([("requirePinnedSession".to_owned(), Value::Bool(true))]),
  };
  let response = link
    .request_until_close(prompt)
    .await
    .map_err(|error| TurnFailure::RunFailed(error.to_string()))?;
  if turn_cancelled(&*state.lock().await, admission_id) {
    return Err(TurnFailure::Cancelled);
  }
  if !response.success {
    let truncated = state
      .lock()
      .await
      .session
      .as_ref()
      .and_then(|hosted| hosted.assistant_stop_reason)
      == Some(eukhe_types::ai::StopReason::Length);
    let prefix_refused = response.error_info == Some(DaemonErrorInfo::PrefixRefused);
    let failure = response
      .error
      .unwrap_or_else(|| "unknown error".to_string());
    eprintln!("eukhe-daemon: acp turn failed: {failure}");
    publish_error_boundary(producer, turn_id).await;
    producer.finish_prompt(turn_id).await;
    let stop_reason = if prefix_refused {
      None
    } else if truncated {
      Some(types::AcpStopReason::MaxTokens)
    } else {
      fetch_autonomous_status(link, &hosted_daemon_session_id, CompletionWait::Run)
        .await
        .ok()
        .and_then(|status| meta::budget_stop_reason(status.budget.as_ref()))
    };
    return Ok(if let Some(stop_reason) = stop_reason {
      stop_response(id, stop_reason)
    } else {
      super::internal_error(id, &format!("eukhe turn failed: {failure}"))
    });
  }
  if expects_input
    && state
      .lock()
      .await
      .session
      .as_ref()
      .is_none_or(|hosted| hosted.output == PromptOutput::AwaitingInput)
  {
    return Err(TurnFailure::RunFailed(
      "The daemon did not identify this prompt's input".to_owned(),
    ));
  }
  let autonomous_status =
    fetch_autonomous_status(link, &hosted_daemon_session_id, CompletionWait::Run)
      .await
      .ok();
  if turn_cancelled(&*state.lock().await, admission_id) {
    return Err(TurnFailure::Cancelled);
  }
  let completion = completion_snapshot(link, &hosted_daemon_session_id)
    .await
    .map_err(|error| TurnFailure::RunFailed(error.to_string()))?;
  if turn_cancelled(&*state.lock().await, admission_id) {
    return Err(TurnFailure::Cancelled);
  }
  let autonomous_meta = autonomous_status
    .as_ref()
    .filter(|status| status.enabled)
    .map(meta::autonomous_meta);
  sessions::publish_usage(link, &hosted_daemon_session_id, producer).await;
  let boundary = types::AcpSessionUpdate::SessionInfoUpdate {
    meta: meta::eukhe_meta(&EukheSessionMeta {
      terminal_quiescence_expected: Some(true),
      ..Default::default()
    }),
  };
  let _ = producer
    .publish(
      &boundary,
      turn_id,
      EukheEventPhase::ResponseBoundary,
      Some(EukheOutcome::Result),
    )
    .await;
  let quiescence = types::AcpSessionUpdate::SessionInfoUpdate {
    meta: meta::eukhe_meta(&EukheSessionMeta {
      autonomous: autonomous_meta,
      quiescence: Some(completion),
      ..Default::default()
    }),
  };
  let _ = producer
    .publish(&quiescence, turn_id, EukheEventPhase::Event, None)
    .await;
  let turn_lost = Arc::clone(&state.lock().await.turn_lost);
  let settled_status = loop {
    let barrier =
      fetch_autonomous_status(link, &hosted_daemon_session_id, CompletionWait::Quiescence);
    let lost = async {
      loop {
        let notified = turn_lost.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if turn_cancelled(&*state.lock().await, admission_id) {
          break;
        }
        notified.await;
      }
    };
    let status = tokio::select! {
        status = barrier => status,
        () = lost => return Err(TurnFailure::Cancelled),
    };
    let status = status.map_err(|error| TurnFailure::LifecycleFailed(error.to_string()))?;
    if turn_cancelled(&*state.lock().await, admission_id) {
      return Err(TurnFailure::Cancelled);
    }
    let children = fetch_rlm_children(link, &hosted_daemon_session_id)
      .await
      .map_err(|error| TurnFailure::LifecycleFailed(error.to_string()))?;
    if turn_cancelled(&*state.lock().await, admission_id) {
      return Err(TurnFailure::Cancelled);
    }
    let terminal_quiescence = quiescence_meta(&children, None);
    if terminal_quiescence.outstanding_subagents != 0 {
      continue;
    }
    producer.finish_prompt(turn_id).await;
    let terminal = types::AcpSessionUpdate::SessionInfoUpdate {
      meta: meta::eukhe_meta(&EukheSessionMeta {
        autonomous: status.enabled.then(|| meta::autonomous_meta(&status)),
        quiescence: Some(terminal_quiescence),
        ..Default::default()
      }),
    };
    let terminal_published = producer
      .publish(
        &terminal,
        turn_id,
        EukheEventPhase::TerminalQuiescence,
        Some(EukheOutcome::Result),
      )
      .await;
    if !terminal_published {
      return Ok(super::internal_error(
        id,
        "Failed to publish ACP completion",
      ));
    }
    break status;
  };
  let (cancelled, assistant_stop_reason) = {
    let guard = state.lock().await;
    (
      turn_cancelled(&guard, admission_id),
      guard
        .session
        .as_ref()
        .and_then(|hosted| hosted.assistant_stop_reason),
    )
  };
  let stop_reason =
    meta::acp_stop_reason_for_status(cancelled, Some(&settled_status), assistant_stop_reason);
  Ok(stop_response(id, stop_reason))
}

async fn completion_snapshot(
  link: &DaemonLink,
  session: &str,
) -> Result<meta::EukheQuiescenceMeta, DaemonCommandError> {
  let children = fetch_rlm_children(link, session).await?;
  let state = link
    .request_data(DaemonCommand::GetState {
      id: None,
      active_session_id: session.to_string(),
      rest: Map::default(),
    })
    .await?;
  let waiting_on =
    serde_json::from_value(state["waitingOn"].clone()).map_err(DaemonCommandError::Decode)?;
  Ok(quiescence_meta(&children, waiting_on))
}

async fn publish_error_boundary(producer: &Arc<UpdateProducer>, turn_id: u64) {
  let boundary = types::AcpSessionUpdate::SessionInfoUpdate {
    meta: meta::eukhe_meta(&EukheSessionMeta {
      terminal_quiescence_expected: Some(false),
      ..Default::default()
    }),
  };
  let _ = producer
    .publish(
      &boundary,
      turn_id,
      EukheEventPhase::ResponseBoundary,
      Some(EukheOutcome::Error),
    )
    .await;
}

async fn failed_turn(
  id: &Value,
  producer: &Arc<UpdateProducer>,
  turn_id: u64,
  error: &impl std::fmt::Display,
) -> Value {
  publish_error_boundary(producer, turn_id).await;
  producer.finish_prompt(turn_id).await;
  super::internal_error(id, &error.to_string())
}

async fn lifecycle_failure(
  id: &Value,
  producer: &Arc<UpdateProducer>,
  turn_id: u64,
  error: &impl std::fmt::Display,
) -> Value {
  producer.finish_prompt(turn_id).await;
  super::internal_error(id, &format!("ACP lifecycle reconciliation failed: {error}"))
}

#[derive(Clone, Copy)]
enum CompletionWait {
  Run,
  Quiescence,
}

/// # Errors
async fn fetch_autonomous_status(
  link: &Arc<DaemonLink>,
  active_session_id: &str,
  wait: CompletionWait,
) -> Result<eukhe_core::orchestration::autonomous::config::AgentAutonomousStatus, DaemonCommandError>
{
  let (wait_for_rlm_quiescence, rest) = match wait {
    CompletionWait::Run => (None, Map::default()),
    CompletionWait::Quiescence => (
      Some(true),
      Map::from_iter([("waitForBackgroundJobs".to_owned(), json!(true))]),
    ),
  };
  let response = link
    .request_until_close(DaemonCommand::WaitForHeadlessCompletion {
      id: None,
      active_session_id: active_session_id.to_string(),
      wait_for_rlm_quiescence,
      rest,
    })
    .await?;
  serde_json::from_value(command_data(response)?).map_err(DaemonCommandError::Decode)
}

/// # Errors
async fn fetch_rlm_children(
  link: &DaemonLink,
  active_session_id: &str,
) -> Result<Vec<Value>, DaemonCommandError> {
  link
    .request_data(DaemonCommand::GetRlmChildren {
      id: None,
      active_session_id: active_session_id.to_string(),
      rest: Map::default(),
    })
    .await?
    .get("children")
    .and_then(Value::as_array)
    .cloned()
    .ok_or(DaemonCommandError::NoChildrenArray)
}

fn outstanding_subagents(children: &[Value]) -> u64 {
  children
    .iter()
    .filter(|child| {
      matches!(
        child.get("status").and_then(Value::as_str),
        Some("queued" | "running")
      )
    })
    .count() as u64
}

fn quiescence_meta(
  children: &[Value],
  waiting_on: Option<eukhe_types::daemon::WaitingOn>,
) -> meta::EukheQuiescenceMeta {
  meta::EukheQuiescenceMeta {
    outstanding_subagents: outstanding_subagents(children),
    remaining_autonomous_continuations: 0,
    waiting_on,
  }
}

#[cfg(test)]
#[path = "daemon_tests.rs"]
mod tests;

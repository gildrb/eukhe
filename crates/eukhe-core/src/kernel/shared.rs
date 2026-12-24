use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eukhe_types::job::JobId;
use serde_json::Value;

use crate::kernel::bootstrap::KernelPythonSkill;

pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[must_use]
pub(crate) fn tail_chars(text: &str, max_chars: usize) -> &str {
  if text.len() <= max_chars {
    return text;
  }
  let start = text
    .char_indices()
    .rev()
    .take(max_chars)
    .last()
    .map_or(text.len(), |(at, _)| at);
  &text[start..]
}

#[must_use]
pub(crate) fn host_request_type(payload: &serde_json::Map<String, Value>) -> Option<&str> {
  payload
    .get("type")
    .and_then(Value::as_str)
    .filter(|kind| !kind.is_empty())
}

pub const HOST_REQUEST_SHUTDOWN_TIMEOUT_MS: u64 = 5_000;
pub const KERNEL_SHUTDOWN_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_SNAPSHOT_DEBOUNCE_MS: u64 = 1_500;
pub const SNAPSHOT_EXECUTION_TIMEOUT_MS: u64 = 5_000;
pub const KERNEL_TERM_GRACE_MS: u64 = 2_000;
pub const KERNEL_KILL_VERIFY_MS: u64 = 1_000;
pub const RESTORE_EXECUTION_TIMEOUT_MS: u64 = 30_000;
#[cfg(not(test))]
pub const BOOTSTRAP_EXECUTION_TIMEOUT_MS: u64 = 30_000;
#[cfg(test)]
pub const BOOTSTRAP_EXECUTION_TIMEOUT_MS: u64 = 500;
pub const KERNEL_ABORT_GRACE_MS: u64 = 1_000;
pub const MAX_LATE_SENT_AGENT_MESSAGE_HANDLERS: usize = 256;

pub const MAX_BACKGROUND_OUTPUT_CHARS: usize = 64 * 1024;

pub const MAX_KERNEL_STDERR_CHARS: usize = 8 * 1024;

pub const FACTORY_ACTIVITY_ACTIONS: [&str; 6] =
  ["graph", "status", "watch", "run", "stop", "resume"];

pub const FACTIVITY_WATCH_TIMEOUT_MS_CAP: u64 = 60_000;

pub const FACTIVITY_SETTLE_TIMEOUT_MS: u64 = 5_000;
pub const MAX_KERNEL_STDERR_LOG_BYTES: u64 = 5 * 1024 * 1024;
pub const KERNEL_STDERR_LOG_BUDGET_MARKER: &str = "[stderr log budget exhausted]\n";

pub const MAX_ATTACHMENT_DATA_CHARS: usize = 10_000_000;

pub const ATTACHMENT_DISPLAY_MIME: &str = "application/vnd.eukhe.attachment+json";
pub const AGENT_MESSAGE_DISPLAY_MIME: &str = "application/vnd.eukhe.agent-message+json";
pub const BASH_ACTIVITY_DISPLAY_MIME: &str = "application/vnd.eukhe.bash-activity+json";
pub const BASH_COMMAND_DISPLAY_MIME: &str = "application/vnd.eukhe.bash-command+json";

pub const EXECUTE_STATUS_OK: &str = "ok";
pub const EXECUTE_STATUS_ERROR: &str = "error";
pub const EXECUTE_STATUS_ABORTED: &str = "aborted";
pub const EXECUTE_STATUS_KILLED: &str = "killed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecuteStatus {
  #[default]
  Ok,
  Error,
  Aborted,
  Killed,
}

impl ExecuteStatus {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      ExecuteStatus::Ok => EXECUTE_STATUS_OK,
      ExecuteStatus::Error => EXECUTE_STATUS_ERROR,
      ExecuteStatus::Aborted => EXECUTE_STATUS_ABORTED,
      ExecuteStatus::Killed => EXECUTE_STATUS_KILLED,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamName {
  Stdout,
  Stderr,
}

pub type StreamCallback =
  Arc<dyn Fn(String, StreamName) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

#[derive(Clone, Default)]
pub enum OutputSink {
  #[default]
  Retain,
  Forward(StreamCallback),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundOutput {
  pub text: String,
  pub dropped_bytes: usize,
  pub dropped_newlines: usize,
}

pub type BackgroundWorkSettledCallback = Arc<dyn Fn() + Send + Sync>;

pub type LateSentAgentMessageCallback = Arc<dyn Fn(KernelSentAgentMessage) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelAttachment {
  pub mime_type: String,
  pub data: String,
  pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelSentAgentMessage {
  pub id: String,
  pub message: String,
  pub delivery_status: SentDeliveryStatus,
  pub receiver_role: Option<ReceiverRole>,
  pub target: SentAgentMessageTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentDeliveryStatus {
  Delivered,
  Queued,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverRole {
  Parent,
  Child,
}

impl ReceiverRole {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      ReceiverRole::Parent => "parent",
      ReceiverRole::Child => "child",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentAgentMessageTarget {
  pub active_session_id: String,
  pub session_id: String,
  pub session_name: Option<String>,
}

impl KernelSentAgentMessage {
  #[must_use]
  pub fn to_json(&self) -> Value {
    let KernelSentAgentMessage {
      id,
      message,
      delivery_status,
      receiver_role,
      target:
        SentAgentMessageTarget {
          active_session_id,
          session_id,
          session_name,
        },
    } = self;
    let delivery = match delivery_status {
      SentDeliveryStatus::Delivered => "delivered",
      SentDeliveryStatus::Queued => "queued",
    };
    let mut value = serde_json::json!({
        "id": id,
        "message": message,
        "deliveryStatus": delivery,
        "target": {
            "activeSessionId": active_session_id,
            "sessionId": session_id,
        },
    });
    if let Some(role) = receiver_role {
      value["receiverRole"] = Value::from(role.as_str());
    }
    if let Some(name) = session_name {
      value["target"]["sessionName"] = Value::from(name.as_str());
    }
    value
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelBashCommands {
  pub first: String,
  pub count: usize,
  pub lines: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelError {
  pub ename: String,
  pub evalue: String,
  pub traceback: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ExecuteResult {
  pub stdout: String,
  pub stderr: String,
  pub result: Option<String>,
  pub attachments: Option<Vec<KernelAttachment>>,
  pub sent_agent_messages: Option<Vec<KernelSentAgentMessage>>,
  pub bash_commands: Option<KernelBashCommands>,
  pub background_output: Option<BackgroundOutput>,
  pub status: ExecuteStatus,
  pub error: Option<KernelError>,
  pub duration_ms: u64,
}

#[derive(Default)]
pub struct ExecuteOptions {
  pub signal: Option<crate::kernel::cancellation::AbortSignal>,
  pub output: OutputSink,
  pub on_late_sent_agent_message: Option<LateSentAgentMessageCallback>,
  pub internal: bool,
  pub protocol_repair: bool,
  pub call: Option<KernelCallContext>,
  pub job: Option<CellJob>,
}

impl ExecuteOptions {
  #[must_use]
  pub(crate) fn call_detached(&self) -> bool {
    self.job.as_ref().is_some_and(CellJob::is_detached)
  }
}

#[derive(Debug, Clone)]
pub struct CellJob {
  id: JobId,
  detached: Arc<AtomicBool>,
}

impl CellJob {
  #[must_use]
  pub fn new(id: JobId) -> Self {
    Self {
      id,
      detached: Arc::default(),
    }
  }

  #[must_use]
  pub fn id(&self) -> &JobId {
    &self.id
  }

  pub fn detach(&self) {
    self.detached.store(true, Ordering::SeqCst);
  }

  #[must_use]
  pub fn is_detached(&self) -> bool {
    self.detached.load(Ordering::SeqCst)
  }

  pub(crate) fn same(&self, other: &Self) -> bool {
    Arc::ptr_eq(&self.detached, &other.detached)
  }
}

pub type KernelCallContext = Arc<dyn eukhe_durable::harness::types::ToolExecutionApi>;

#[derive(Debug, Clone)]
pub struct HostRequestPayload {
  pub data: Value,
  pub cell_source_code: Option<String>,
}

#[derive(Clone)]
pub struct KernelHostRequest {
  pub request_type: String,
  pub data: Value,
  pub cell_source_code: Option<String>,
  pub call: Option<KernelCallContext>,
  pub signal: Option<crate::kernel::cancellation::AbortSignal>,
}

pub trait KernelHostDispatch: Send + Sync {
  fn dispatch(&self, request: KernelHostRequest) -> HostHandlerFuture;
  fn serves(&self, request_type: &str) -> bool;
}

#[must_use]
pub fn host_request_unavailable(request_type: &str) -> anyhow::Error {
  anyhow::anyhow!("host request type \"{request_type}\" is not available in this session")
}

pub type HostHandlerFuture = Pin<Box<dyn Future<Output = anyhow::Result<Value>> + Send>>;
pub type HostHandlerFn = Arc<dyn Fn(HostRequestPayload) -> HostHandlerFuture + Send + Sync>;

pub trait HostRequestHandler: Send + Sync {
  fn handle(&self, payload: HostRequestPayload) -> HostHandlerFuture;
}

impl<F> HostRequestHandler for F
where
  F: Fn(HostRequestPayload) -> HostHandlerFuture + Send + Sync,
{
  fn handle(&self, payload: HostRequestPayload) -> HostHandlerFuture {
    self(payload)
  }
}

pub fn host_handler<F, Fut>(f: F) -> HostHandlerFn
where
  F: Fn(HostRequestPayload) -> Fut + Send + Sync + 'static,
  Fut: Future<Output = anyhow::Result<Value>> + Send + 'static,
{
  Arc::new(move |payload| Box::pin(f(payload)) as HostHandlerFuture)
}

#[derive(Clone, Default)]
pub struct HostRequestHandlers {
  handlers: Arc<HashMap<String, HostHandlerFn>>,
  dispatch: Option<Arc<dyn KernelHostDispatch>>,
}

impl HostRequestHandlers {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  #[must_use]
  pub fn with_dispatch(dispatch: Arc<dyn KernelHostDispatch>) -> Self {
    Self {
      handlers: Arc::default(),
      dispatch: Some(dispatch),
    }
  }

  #[must_use]
  pub fn dispatch(&self) -> Option<&Arc<dyn KernelHostDispatch>> {
    self.dispatch.as_ref()
  }

  #[must_use]
  pub fn serves(&self, request_type: &str) -> bool {
    match &self.dispatch {
      Some(dispatch) => dispatch.serves(request_type),
      None => self.handlers.contains_key(request_type),
    }
  }

  pub fn iter(&self) -> impl Iterator<Item = (&str, &HostHandlerFn)> {
    self
      .handlers
      .iter()
      .map(|(request_type, handler)| (request_type.as_str(), handler))
  }

  pub fn register(&mut self, request_type: impl Into<String>, handler: HostHandlerFn) {
    let mut map = Arc::try_unwrap(std::mem::take(&mut self.handlers))
      .unwrap_or_else(|shared| (*shared).clone());
    map.insert(request_type.into(), handler);
    self.handlers = Arc::new(map);
  }

  pub fn merge(&mut self, other: Self) {
    if other.dispatch.is_some() {
      self.dispatch = other.dispatch;
    }
    let other_map = Arc::try_unwrap(other.handlers).unwrap_or_else(|shared| (*shared).clone());
    let mut map = Arc::try_unwrap(std::mem::take(&mut self.handlers))
      .unwrap_or_else(|shared| (*shared).clone());
    for (key, handler) in other_map {
      map.insert(key, handler);
    }
    self.handlers = Arc::new(map);
  }

  #[must_use]
  pub fn get(&self, request_type: &str) -> Option<&HostHandlerFn> {
    self.handlers.get(request_type)
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.handlers.is_empty()
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.handlers.len()
  }
}

#[derive(Debug, Clone)]
pub struct KernelSnapshotConfig {
  pub path: std::path::PathBuf,
  pub manifest_path: std::path::PathBuf,
  pub max_bytes: Option<u64>,
  pub max_variable_bytes: Option<u64>,
  pub debounce_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeptCredentials(pub(crate) BTreeSet<String>);

impl KeptCredentials {
  #[must_use]
  pub fn new(names: impl IntoIterator<Item = String>) -> Self {
    Self(names.into_iter().collect())
  }
}

#[derive(Clone, Default)]
pub struct KernelManagerOptions {
  pub python: Option<std::path::PathBuf>,
  pub cwd: Option<std::path::PathBuf>,
  pub env: HashMap<String, String>,
  pub session_id: Option<String>,
  pub host_handlers: HostRequestHandlers,
  pub python_skills: Vec<KernelPythonSkill>,
  pub on_background_work_settled: Option<BackgroundWorkSettledCallback>,
  pub snapshot: Option<KernelSnapshotConfig>,
  pub bootstrap_code: Option<String>,
  pub stderr_log_path: Option<std::path::PathBuf>,
  pub transport: crate::kernel::transport::KernelTransport,
  pub kept_credentials: KeptCredentials,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct KernelShutdownOptions {
  pub snapshot: bool,
  pub drain_host_requests: bool,
}

pub fn parse_attachment_display(
  payload: &Value,
) -> Option<Result<KernelAttachment, AttachmentOversized>> {
  let obj = payload.as_object()?;
  let mime_type = obj.get("mime_type")?.as_str()?;
  let data = obj.get("data")?.as_str()?;
  if data.len() > MAX_ATTACHMENT_DATA_CHARS {
    return Some(Err(AttachmentOversized));
  }
  Some(Ok(KernelAttachment {
    mime_type: mime_type.to_string(),
    data: data.to_string(),
    path: obj.get("path").and_then(Value::as_str).map(str::to_string),
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachmentOversized;

pub fn parse_sent_agent_message(payload: &Value) -> Option<KernelSentAgentMessage> {
  let obj = payload.as_object()?;
  let target = obj.get("target")?.as_object()?;
  let id = obj.get("id")?.as_str()?;
  let message = obj.get("message")?.as_str()?;
  let delivery_status = match obj.get("deliveryStatus")?.as_str()? {
    "delivered" => SentDeliveryStatus::Delivered,
    "queued" => SentDeliveryStatus::Queued,
    _ => return None,
  };
  let active_session_id = target.get("activeSessionId")?.as_str()?;
  let session_id = target.get("sessionId")?.as_str()?;
  let receiver_role = match obj.get("receiverRole").and_then(Value::as_str) {
    Some("parent") => Some(ReceiverRole::Parent),
    Some("child") => Some(ReceiverRole::Child),
    _ => None,
  };
  Some(KernelSentAgentMessage {
    id: id.to_string(),
    message: message.to_string(),
    delivery_status,
    receiver_role,
    target: SentAgentMessageTarget {
      active_session_id: active_session_id.to_string(),
      session_id: session_id.to_string(),
      session_name: target
        .get("sessionName")
        .and_then(Value::as_str)
        .map(str::to_string),
    },
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn sent_agent_message_json_matches_ts_wire_shape() {
    let sent = KernelSentAgentMessage {
      id: "agentmsg_1".to_string(),
      message: "Ping.\nThen report back.".to_string(),
      delivery_status: SentDeliveryStatus::Delivered,
      receiver_role: Some(ReceiverRole::Parent),
      target: SentAgentMessageTarget {
        active_session_id: "worker-active".to_string(),
        session_id: "worker-session".to_string(),
        session_name: Some("Worker".to_string()),
      },
    };
    assert_eq!(
      sent.to_json(),
      json!({
          "id": "agentmsg_1",
          "message": "Ping.\nThen report back.",
          "deliveryStatus": "delivered",
          "receiverRole": "parent",
          "target": {
              "activeSessionId": "worker-active",
              "sessionId": "worker-session",
              "sessionName": "Worker",
          },
      })
    );
    let queued = KernelSentAgentMessage {
      id: "agentmsg_2".to_string(),
      message: "Ping.".to_string(),
      delivery_status: SentDeliveryStatus::Queued,
      receiver_role: None,
      target: SentAgentMessageTarget {
        active_session_id: "a1".to_string(),
        session_id: "s1".to_string(),
        session_name: None,
      },
    };
    assert_eq!(
      queued.to_json(),
      json!({
          "id": "agentmsg_2",
          "message": "Ping.",
          "deliveryStatus": "queued",
          "target": { "activeSessionId": "a1", "sessionId": "s1" },
      })
    );
  }
}

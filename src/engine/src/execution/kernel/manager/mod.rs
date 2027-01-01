use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use std::io::Write;

use anyhow::anyhow;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{oneshot, Notify};

use crate::execution::kernel::cancellation::{merge_signals, AbortSignal};
use crate::execution::kernel::live_kernels;
use crate::execution::kernel::orphan_journal;
use crate::execution::kernel::protocol::{Event, Request, REPL_PROTOCOL_VERSION};
use crate::execution::kernel::shared::FACTORY_ACTIVITY_ACTIONS;
use crate::execution::kernel::shared::{
  parse_attachment_display, parse_sent_agent_message, BackgroundOutput, CellJob, ExecuteOptions,
  ExecuteResult, ExecuteStatus, HostRequestPayload, KernelAttachment, KernelBashCommands,
  KernelError, KernelManagerOptions, KernelSentAgentMessage, KernelShutdownOptions,
  LateSentAgentMessageCallback, OutputSink, StreamName, AGENT_MESSAGE_DISPLAY_MIME,
  ATTACHMENT_DISPLAY_MIME, BASH_ACTIVITY_DISPLAY_MIME, BASH_COMMAND_DISPLAY_MIME,
  DEFAULT_SNAPSHOT_DEBOUNCE_MS, FACTIVITY_SETTLE_TIMEOUT_MS, FACTIVITY_WATCH_TIMEOUT_MS_CAP,
  HOST_REQUEST_SHUTDOWN_TIMEOUT_MS, KERNEL_ABORT_GRACE_MS, KERNEL_SHUTDOWN_TIMEOUT_MS,
  KERNEL_STDERR_LOG_BUDGET_MARKER, MAX_ATTACHMENT_DATA_CHARS, MAX_BACKGROUND_OUTPUT_CHARS,
  MAX_KERNEL_STDERR_CHARS, MAX_KERNEL_STDERR_LOG_BYTES, MAX_LATE_SENT_AGENT_MESSAGE_HANDLERS,
  RESTORE_EXECUTION_TIMEOUT_MS, SNAPSHOT_EXECUTION_TIMEOUT_MS,
};
use crate::execution::kernel::state_snapshot::{
  RestoreResult, SnapshotResult, SnapshotSkip, DEFAULT_SNAPSHOT_MAX_BYTES,
  DEFAULT_SNAPSHOT_MAX_VARIABLE_BYTES,
};

const READY_TIMEOUT_MS: u64 = 30_000;
const REPAIR_STEP_TIMEOUT_MS: u64 = 30_000;
const MCP_STATUS_SETTLE_MARGIN_MS: u64 = 5_000;
const REMOTE_CALL_SETTLE_MARGIN_MS: u64 = 5_000;

#[derive(Debug, thiserror::Error)]
pub enum RemoteCallError {
  #[error("the kernel is not running")]
  NotRunning,
  #[error("the call could not reach the kernel: {0:#}")]
  Unreachable(#[source] anyhow::Error),
  #[error("the call could not reach the kernel: the kernel stopped before it replied")]
  Stopped,
  #[error("{function} is not a @remote function of this kernel")]
  Unknown { function: String },
  #[error("{function} did not finish within {timeout_ms} ms")]
  Timeout { function: String, timeout_ms: u64 },
  #[error("{function} failed: {message}")]
  Failed { function: String, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpLaneRequest {
  ToolCall { server: String, tool: String },
  Resource { server: String },
}

impl std::fmt::Display for McpLaneRequest {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::ToolCall { server, tool } => write!(f, "mcp tool call {server}/{tool}"),
      Self::Resource { server } => write!(f, "mcp resource request to {server}"),
    }
  }
}
/// Why an MCP lane request ([`ReplKernelManager::mcp_tool_call`],
/// [`ReplKernelManager::mcp_resource`]) failed.
#[derive(Debug, thiserror::Error)]
pub enum McpLaneError {
  #[error("the kernel is not running")]
  NotRunning,
  #[error("{request} could not reach the kernel: {source:#}")]
  Unreachable {
    request: McpLaneRequest,
    #[source]
    source: anyhow::Error,
  },
  #[error("{request} did not settle within {bound_ms} ms")]
  Unsettled {
    request: McpLaneRequest,
    bound_ms: u64,
  },
  #[error("{message}")]
  Failed { message: String },
  #[error("{request} failed: {}", status.as_deref().unwrap_or("unset status"))]
  Status {
    request: McpLaneRequest,
    status: Option<String>,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpResource<'a> {
  List,
  Read { uri: &'a str },
}
pub type KernelBootstrapProgressHandler = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
pub struct KernelStartOptions {
  pub signal: Option<AbortSignal>,
  pub on_bootstrap_progress: Option<KernelBootstrapProgressHandler>,
}

pub(crate) use crate::execution::kernel::shared::lock;

fn running_output_bytes(list: &Value) -> u64 {
  list
    .get("activities")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter(|row| row.get("status").and_then(Value::as_str) == Some("running"))
    .filter_map(|row| row.get("outputBytes").and_then(Value::as_u64))
    .fold(0, u64::wrapping_add)
}

fn reply_status(fields: &Value) -> Option<&str> {
  fields.get("status").and_then(Value::as_str)
}

fn reply_succeeded(fields: &Value) -> bool {
  reply_status(fields) == Some("ok")
}

enum LaneReply {
  Success(Value),
  Failed(Value),
  Unreachable(anyhow::Error),
  Stopped,
  TimedOut,
}

#[derive(Debug, thiserror::Error)]
#[error("lane request deadline expired before the frame was committed")]
struct LaneAdmissionExpired;

struct LaneFrame {
  frame: Value,
  timeout: Option<Duration>,
}

impl LaneFrame {
  fn new(frame: Value) -> Self {
    let timeout = frame
      .get("timeout_ms")
      .and_then(Value::as_u64)
      .filter(|ms| *ms > 0)
      .map(Duration::from_millis);
    Self { frame, timeout }
  }

  fn after_admission(mut self, elapsed: Duration) -> anyhow::Result<String> {
    if let Some(timeout) = self.timeout {
      let Some(remaining) = timeout
        .checked_sub(elapsed)
        .filter(|remaining| !remaining.is_zero())
      else {
        return Err(::core::convert::Into::into(LaneAdmissionExpired));
      };
      self.frame["timeout_ms"] = json!(remaining.as_secs_f64() * 1_000.0);
    }
    let mut line = self.frame.to_string();
    line.push('\n');
    Ok(line)
  }
}

async fn commit_lane_frame(
  deadline: Option<tokio::time::Sleep>,
  write: impl Future<Output = anyhow::Result<()>>,
) -> anyhow::Result<()> {
  if let Some(deadline) = deadline {
    tokio::select! {
      biased;
      () = deadline => Err(LaneAdmissionExpired.into()),
      result = write => result,
    }
  } else {
    write.await
  }
}

struct LaneWaiter<'a> {
  inner: &'a Inner,
  id: String,
}

impl<'a> LaneWaiter<'a> {
  fn enroll(inner: &'a Inner) -> (Self, oneshot::Receiver<Value>) {
    let id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel();
    lock(&inner.guarded).lane_waiters.insert(id.clone(), tx);
    (Self { inner, id }, rx)
  }

  async fn settle(
    self,
    deadline: tokio::time::Sleep,
    write: impl Future<Output = anyhow::Result<()>>,
    rx: oneshot::Receiver<Value>,
  ) -> LaneReply {
    let operation = async {
      if let Err(error) = write.await {
        return if error.is::<LaneAdmissionExpired>() {
          LaneReply::TimedOut
        } else {
          LaneReply::Unreachable(error)
        };
      }
      match rx.await {
        Ok(fields) if reply_succeeded(&fields) => LaneReply::Success(fields),
        Ok(fields) => LaneReply::Failed(fields),
        Err(_) => LaneReply::Stopped,
      }
    };
    tokio::select! {
      biased;
      () = deadline => LaneReply::TimedOut,
      reply = operation => reply,
    }
  }
}

impl Drop for LaneWaiter<'_> {
  fn drop(&mut self) {
    lock(&self.inner.guarded).lane_waiters.remove(&self.id);
  }
}

impl LaneReply {
  fn activity(self, name: &str) -> anyhow::Result<Value> {
    match self {
      Self::Success(fields) => Ok(fields),
      Self::Unreachable(error) => Err(error),
      Self::Stopped | Self::TimedOut => {
        Err(anyhow!("Kernel {name} activity request did not settle"))
      }
      Self::Failed(fields) => Err(fields.get("reason").and_then(Value::as_str).map_or_else(
        || anyhow!("Kernel {name} activity failed"),
        |reason| anyhow!("{reason}"),
      )),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum KernelState {
  #[default]
  Idle,
  Starting,
  Running,
  Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExitInfo {
  code: Option<i32>,
  signal: Option<i32>,
}

#[derive(Default)]
struct ExecBuffers {
  stdout: String,
  stderr: String,
  result: Option<String>,
  result_bytes: usize,
  attachment_bytes: usize,
  attachments: Vec<KernelAttachment>,
  sent_agent_messages: Vec<KernelSentAgentMessage>,
  bash_commands: Option<KernelBashCommands>,
  error: Option<KernelError>,
  status: ExecuteStatus,
  done_fields: Option<Value>,
  watcher_done: Option<oneshot::Sender<()>>,
  settled: bool,
}

pub(crate) struct ActiveExecution {
  request_id: String,
  code: Arc<str>,
  started: Instant,
  opts: ExecuteOptions,
  invalidates_capture: bool,
  buffers: Mutex<ExecBuffers>,
  result_tx: Mutex<Option<oneshot::Sender<anyhow::Result<InternalExecuteResult>>>>,
}

pub(crate) struct InternalExecuteResult {
  result: ExecuteResult,
  done_fields: Option<Value>,
}

impl InternalExecuteResult {
  fn aborted(started: Instant) -> Self {
    Self {
      result: ExecuteResult {
        stdout: String::new(),
        stderr: String::new(),
        result: None,
        attachments: None,
        sent_agent_messages: None,
        bash_commands: None,
        background_output: None,
        status: ExecuteStatus::Aborted,
        error: None,
        duration_ms: started.elapsed().as_millis() as u64,
      },
      done_fields: None,
    }
  }
}

struct MemoSlot {
  done: AtomicBool,
  failed: Mutex<Option<String>>,
  notify: Notify,
}

impl MemoSlot {
  fn new() -> Arc<Self> {
    Arc::new(Self {
      done: AtomicBool::new(false),
      failed: Mutex::new(None),
      notify: Notify::new(),
    })
  }

  fn outcome(&self) -> anyhow::Result<()> {
    if let Some(err) = &*lock(&self.failed) {
      Err(anyhow!("{err}"))
    } else {
      Ok(())
    }
  }

  async fn wait(&self) -> anyhow::Result<()> {
    loop {
      let notified = self.notify.notified();
      if self.done.load(Ordering::SeqCst) {
        return self.outcome();
      }
      notified.await;
    }
  }

  async fn wait_or_abort(&self, signal: Option<&AbortSignal>) -> Option<anyhow::Result<()>> {
    let Some(signal) = signal else {
      return Some(self.wait().await);
    };
    if signal.is_aborted() {
      return None;
    }
    tokio::select! {
        result = self.wait() => Some(result),
        () = signal.cancelled() => None,
    }
  }

  fn clear_if_current(self: &Arc<Self>, memo: &Mutex<Option<Arc<Self>>>) {
    lock(memo).take_if(|current| Arc::ptr_eq(current, self));
  }

  fn finish(&self, error: Option<anyhow::Error>) {
    if let Some(err) = error {
      *lock(&self.failed) = Some(format!("{err:#}"));
    }
    self.done.store(true, Ordering::SeqCst);
    self.notify.notify_waiters();
  }
}

struct RepairOwner {
  superseded: AtomicBool,
}

struct RepairHandle {
  owner: Arc<RepairOwner>,
  slot: Arc<MemoSlot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ManifestStat {
  mtime: std::time::SystemTime,
  size: u64,
}

struct RestoredNamespaceSkip {
  manifest_stat: Option<ManifestStat>,
  completed_executions: u64,
}

#[derive(Clone)]
struct CaptureFreshness {
  user_executions: u64,
  epoch: u64,
  payload_stat: ManifestStat,
  manifest_stat: ManifestStat,
  result: SnapshotResult,
  live_over_cap: bool,
}

// The mirrored TS API shape is deliberate (the booleans are the
// product's own surface, not a refactor target).
#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct Guarded {
  state: KernelState,
  start_generation: u64,
  graceful_shutdown_generation: Option<u64>,
  teardown_in_flight: u32,
  startup_protocol_error: Option<String>,
  pending_rebootstrap: bool,
  pending_restore: bool,
  completed_executions: u64,
  user_executions: u64,
  restore_incomplete: bool,
  restore_boot_hold: Option<u64>,
  #[allow(clippy::option_option)] // the tri-state IS the semantics
  restored_manifest_stat: Option<Option<ManifestStat>>,
  restored_namespace_skip: Option<RestoredNamespaceSkip>,
  capture_freshness: Option<CaptureFreshness>,
  freshness_epoch: u64,
  capture_sequence: u64,
  background: Background,
  flushing_snapshot_for_dispose: bool,
  protocol_repair: Option<Arc<RepairHandle>>,
  kernel_stderr: String,
  background_bash_handles: HashMap<String, i32>,
  late_handlers: VecDeque<(String, LateSentAgentMessageCallback)>,
  pending_done_waiters: HashMap<String, oneshot::Sender<()>>,
  lane_waiters: HashMap<String, oneshot::Sender<Value>>,
  host_inflight: Vec<tokio::task::JoinHandle<()>>,
  active_execution: Option<Arc<ActiveExecution>>,
  last_cell_code: Option<Arc<str>>,
  ready_tx: Option<oneshot::Sender<anyhow::Result<i64>>>,
}

impl Guarded {
  fn invalidate_capture(&mut self) {
    self.capture_freshness = None;
    self.freshness_epoch += 1;
  }
}

struct ChildHandle {
  pid: i32,
  stdin: Arc<tokio::sync::Mutex<Option<tokio::process::ChildStdin>>>,
  exit_rx: tokio::sync::watch::Receiver<Option<ExitInfo>>,
  orphan_reap: OrphanReap,
}

enum OrphanReap {
  Journal(std::path::PathBuf),
  Stub,
}

#[derive(Clone)]
pub struct ReplKernelManager {
  pub(crate) inner: Arc<Inner>,
}

impl std::fmt::Debug for ReplKernelManager {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("ReplKernelManager")
      .field("running", &self.is_running())
      .field("defunct", &self.is_defunct())
      .field("owner_session_id", &self.owner_session_id())
      .finish()
  }
}

pub(crate) struct Inner {
  options: KernelManagerOptions,
  freshness_stat_probe: std::sync::atomic::AtomicBool,
  resolved_python: Mutex<Option<crate::execution::kernel::KernelPython>>,
  guarded: Mutex<Guarded>,
  child: Mutex<Option<ChildHandle>>,
  execution_queue: tokio::sync::Mutex<()>,
  start_memo: Mutex<Option<Arc<MemoSlot>>>,
  shutdown_memo: Mutex<Option<Arc<MemoSlot>>>,
  rebootstrap_memo: Mutex<Option<Arc<MemoSlot>>>,
  flush_memo: Mutex<Option<Arc<MemoSlot>>>,
  snapshot_timer: Mutex<Option<tokio::task::JoinHandle<()>>>,
  stderr_closed: Notify,
  stderr_closed_flag: AtomicBool,
  background_jobs_settled: Notify,
  stderr_log: Mutex<Option<Arc<Mutex<StderrLog>>>>,
  cell_jobs: Mutex<Vec<CellJob>>,
  stream_bytes: AtomicU64,
  blocking_waits: tokio::sync::watch::Sender<usize>,
}

struct StderrLog {
  file: std::fs::File,
  budget: u64,
}

struct PendingCellJob {
  inner: Arc<Inner>,
  job: CellJob,
}

impl PendingCellJob {
  fn enroll(inner: &Arc<Inner>, job: CellJob) -> Self {
    lock(&inner.cell_jobs).push(job.clone());
    Self {
      inner: Arc::clone(inner),
      job,
    }
  }
}

impl Drop for PendingCellJob {
  fn drop(&mut self) {
    lock(&self.inner.cell_jobs).retain(|job| !job.same(&self.job));
    self.inner.background_jobs_settled.notify_waiters();
  }
}

impl Inner {
  fn kill(&self) {
    self.supersede_protocol_repair();
    lock(&self.guarded).state = KernelState::Shutdown;
    live_kernels::remove(self);
    self.cleanup_resources(Signal::Kill);
  }

  async fn lane_request(&self, bound_ms: u64, frame: impl FnOnce(&str) -> Value) -> LaneReply {
    let started = tokio::time::Instant::now();
    let deadline = tokio::time::sleep(Duration::from_millis(bound_ms));
    let (waiter, rx) = LaneWaiter::enroll(self);
    let frame = LaneFrame::new(frame(&waiter.id));
    let write_deadline = frame
      .timeout
      .map(|timeout| tokio::time::sleep(timeout.saturating_sub(started.elapsed())));
    let write = self.write_line_with(|| frame.after_admission(started.elapsed()));
    let write = commit_lane_frame(write_deadline, write);
    waiter.settle(deadline, write, rx).await
  }

  fn notify_background_work_settled(&self) {
    self.background_jobs_settled.notify_waiters();
    let Some(callback) = self.options.on_background_work_settled.clone() else {
      return;
    };
    if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback())) {
      let reason = panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string());
      self.append_diagnostic(&format!(
        "background work settled callback failed: {reason}"
      ));
    }
  }
}

impl Drop for Inner {
  fn drop(&mut self) {
    self.kill();
  }
}

mod delegations;
mod events;
mod execution;
mod frames;
mod host_requests;
mod repair;
mod requests;
mod snapshot;
mod startup;
mod teardown;

use requests::{describe_failure, Background, Signal};
pub(crate) use startup::local_env;

impl ReplKernelManager {
  #[must_use]
  pub fn new(options: KernelManagerOptions) -> Self {
    let inner = Arc::new(Inner {
      options,
      freshness_stat_probe: std::sync::atomic::AtomicBool::new(false),
      resolved_python: Mutex::new(None),
      guarded: Mutex::new(Guarded::default()),
      child: Mutex::new(None),
      execution_queue: tokio::sync::Mutex::new(()),
      start_memo: Mutex::new(None),
      shutdown_memo: Mutex::new(None),
      rebootstrap_memo: Mutex::new(None),
      flush_memo: Mutex::new(None),
      snapshot_timer: Mutex::new(None),
      stderr_closed: Notify::new(),
      stderr_closed_flag: AtomicBool::new(false),
      background_jobs_settled: Notify::new(),
      stderr_log: Mutex::new(None),
      cell_jobs: Mutex::new(Vec::new()),
      stream_bytes: AtomicU64::new(0),
      blocking_waits: tokio::sync::watch::channel(0).0,
    });
    Self { inner }
  }

  #[must_use]
  pub fn owner_session_id(&self) -> Option<&str> {
    self.inner.options.session_id.as_deref()
  }

  #[must_use]
  pub fn has_background_work(&self) -> bool {
    !lock(&self.inner.guarded).background_bash_handles.is_empty()
  }

  #[must_use]
  pub fn detached_job(&self) -> Option<eukhe_types::job::JobId> {
    lock(&self.inner.cell_jobs)
      .iter()
      .find(|job| job.is_detached())
      .map(|job| job.id().clone())
  }

  #[must_use]
  pub fn background_job_count(&self) -> usize {
    lock(&self.inner.guarded).background_bash_handles.len()
      + usize::from(self.detached_job().is_some())
  }

  #[must_use]
  pub fn blocking_waits(&self) -> tokio::sync::watch::Receiver<usize> {
    self.inner.blocking_waits.subscribe()
  }

  pub async fn background_jobs_settled(&self) {
    loop {
      let settled = self.inner.background_jobs_settled.notified();
      let mut settled = std::pin::pin!(settled);
      settled.as_mut().enable();
      if self.background_job_count() == 0 {
        return;
      }
      settled.await;
    }
  }

  pub async fn job_output_progress(&self) -> u64 {
    let streams = self.inner.stream_bytes.load(Ordering::Relaxed);
    if self.background_job_count() == 0 {
      return streams;
    }
    let handles = self
      .bash_activity("list", None, 0)
      .await
      .map_or(0, |list| running_output_bytes(&list));
    streams.wrapping_add(handles)
  }

  #[must_use]
  pub fn process_id(&self) -> Option<i32> {
    lock(&self.inner.child).as_ref().map(|c| c.pid)
  }

  #[must_use]
  pub fn is_running(&self) -> bool {
    lock(&self.inner.guarded).state == KernelState::Running
  }

  #[must_use]
  pub fn is_defunct(&self) -> bool {
    lock(&self.inner.guarded).state == KernelState::Shutdown
  }

  #[must_use]
  pub fn kernel_stderr(&self) -> String {
    lock(&self.inner.guarded).kernel_stderr.clone()
  }

  /// # Errors
  pub async fn start(&self, options: KernelStartOptions) -> anyhow::Result<()> {
    enum Startup {
      Join(Arc<MemoSlot>),
      Begin(Arc<MemoSlot>),
    }
    if !AbortSignal::is_active(options.signal.as_ref()) {
      return Err(anyhow!("Kernel startup aborted"));
    }
    let startup = {
      let mut memo = lock(&self.inner.start_memo);
      if let Some(current) = &*memo {
        Startup::Join(Arc::clone(current))
      } else {
        let slot = MemoSlot::new();
        *memo = Some(Arc::clone(&slot));
        Startup::Begin(slot)
      }
    };
    let slot = match startup {
      Startup::Join(existing) => {
        return existing
          .wait_or_abort(options.signal.as_ref())
          .await
          .unwrap_or_else(|| Err(anyhow!("Kernel startup aborted")))
      }
      Startup::Begin(slot) => slot,
    };
    let inner = Arc::clone(&self.inner);
    let run_slot = Arc::clone(&slot);
    let wait_signal = options.signal.clone();
    let kernel = Arc::clone(&inner);
    let worker = tokio::spawn(async move { kernel.do_start(&options).await });
    let task = tokio::spawn(async move {
      let result = worker.await.unwrap_or_else(|error| Err(anyhow!(error)));
      run_slot.finish(result.as_ref().err().map(|e| anyhow!("{e:#}")));
      if result.is_err() {
        run_slot.clear_if_current(&inner.start_memo);
      }
      result
    });
    let joined = if let Some(signal) = wait_signal.as_ref() {
      tokio::select! {
        result = task => result,
        () = signal.cancelled() => return Err(anyhow!("Kernel startup aborted")),
      }
    } else {
      task.await
    };
    match joined {
      Ok(_) if wait_signal.is_some() => slot.outcome(),
      Ok(result) => result,
      Err(join_error) => {
        slot.finish(Some(anyhow!("{join_error}")));
        slot.clear_if_current(&self.inner.start_memo);
        Err(anyhow!(join_error))
      }
    }
  }

  /// # Errors
  pub async fn execute(&self, code: &str, opts: ExecuteOptions) -> anyhow::Result<ExecuteResult> {
    self
      .execute_bounded(code, opts, /*execution_timeout_ms*/ None)
      .await
  }

  /// # Errors
  pub(crate) async fn execute_bounded(
    &self,
    code: &str,
    opts: ExecuteOptions,
    execution_timeout_ms: Option<u64>,
  ) -> anyhow::Result<ExecuteResult> {
    let _pending = opts
      .job
      .clone()
      .map(|job| PendingCellJob::enroll(&self.inner, job));
    self.wait_for_protocol_repair(opts.signal.as_ref()).await?;
    let result = self
      .enqueue_request(
        Request::Execute {
          code: code.to_owned(),
        },
        opts,
        execution_timeout_ms,
      )
      .await?;
    if result.result.status == ExecuteStatus::Ok {
      self.schedule_snapshot();
    }
    Ok(result.result)
  }

  /// # Errors
  pub async fn bash_activity(
    &self,
    action: &str,
    activity_id: Option<&str>,
    lines: usize,
  ) -> anyhow::Result<Value> {
    if !self.is_running() {
      return Err(anyhow!("Kernel is not running"));
    }
    match action {
      "list" => {}
      "tail" | "kill" => {
        if activity_id.map_or("", str::trim).is_empty() {
          return Err(anyhow!(
            "bash activity tail/kill requires string activityId"
          ));
        }
        if action == "tail" && !(1..=200).contains(&lines) {
          return Err(anyhow!("lines must be an integer between 1 and 200"));
        }
      }
      _ => return Err(anyhow!("unknown bash activity action")),
    }
    self
      .inner
      .lane_request(3_000, |id| {
        json!({"type": "bash_activity", "id": id, "action": action,
                   "activityId": activity_id, "lines": lines})
      })
      .await
      .activity("bash")
  }

  /// # Errors
  pub async fn factory_activity(
    &self,
    action: &str,
    run_id: Option<&str>,
    spec_id: Option<&str>,
    timeout_ms: Option<u64>,
  ) -> anyhow::Result<Value> {
    if !self.is_running() {
      return Err(anyhow!("Kernel is not running"));
    }
    if !FACTORY_ACTIVITY_ACTIONS.contains(&action) {
      return Err(anyhow!("unknown factory activity action"));
    }
    let timeout_ms = timeout_ms.unwrap_or(0).min(FACTIVITY_WATCH_TIMEOUT_MS_CAP);
    let bound_ms = FACTIVITY_SETTLE_TIMEOUT_MS
      + if action == "watch" {
        timeout_ms + FACTIVITY_SETTLE_TIMEOUT_MS
      } else {
        0
      };
    let mut fields = self
      .inner
      .lane_request(bound_ms, |id| {
        json!({
            "type": "factory_activity",
            "id": id,
            "action": action,
            "runId": run_id,
            "specId": spec_id,
            "timeoutMs": timeout_ms,
        })
      })
      .await
      .activity("factory")?;
    fields
      .as_object_mut()
      .and_then(|object| object.remove("result"))
      .ok_or_else(|| anyhow!("Kernel factory activity reply carried no result"))
  }

  pub async fn snapshot_state(&self) -> Option<SnapshotResult> {
    self.capture_snapshot(None, false).await
  }

  pub async fn prune_oversized_variables(&self) -> Option<SnapshotResult> {
    self
      .capture_snapshot(Some(SNAPSHOT_EXECUTION_TIMEOUT_MS), true)
      .await
  }

  pub async fn restore_state(&self) -> Option<RestoreResult> {
    self.perform_restore(false).await
  }

  pub fn mark_restored_namespace_fresh(&self) {
    self.inner.mark_restored_namespace_fresh();
  }

  pub async fn list_namespace_names(&self, signal: Option<AbortSignal>) -> Option<Vec<String>> {
    if !self.is_running() {
      return None;
    }
    let opts = ExecuteOptions {
      internal: true,
      signal,
      ..ExecuteOptions::default()
    };
    match self.enqueue_request(Request::ListNames, opts, None).await {
      Ok(r) if r.result.status == ExecuteStatus::Ok => Some(
        r.done_fields
          .as_ref()
          .map_or_default(|fields| snapshot::as_string_array(fields, "names")),
      ),
      Ok(r) => {
        self.inner.append_diagnostic(&format!(
          "namespace listing failed: {}",
          describe_failure(&r.result)
        ));
        None
      }
      Err(error) => {
        self
          .inner
          .append_diagnostic(&format!("namespace listing error: {error:#}"));
        None
      }
    }
  }

  pub async fn mcp_tool_listing(
    &self,
    servers: &[String],
    per_server_timeout_ms: u64,
  ) -> Option<Vec<Value>> {
    if !self.is_running() {
      return None;
    }
    if servers.is_empty() {
      return Some(Vec::new());
    }
    let bound_ms = per_server_timeout_ms.saturating_add(MCP_STATUS_SETTLE_MARGIN_MS);
    let reply = self
      .inner
      .lane_request(bound_ms, |id| {
        json!({
            "type": "mcp_status",
            "id": id,
            "servers": servers,
            "timeout_ms": per_server_timeout_ms,
        })
      })
      .await;
    match reply {
      LaneReply::Success(mut fields) => {
        return Some(
          fields
            .get_mut("connections")
            .and_then(Value::as_array_mut)
            .map_or_default(std::mem::take),
        )
      }
      LaneReply::Unreachable(error) => self
        .inner
        .append_diagnostic(&format!("mcp tool listing error: {error:#}")),
      LaneReply::Stopped | LaneReply::TimedOut => self
        .inner
        .append_diagnostic("mcp tool listing did not settle inside the per-server bound"),
      LaneReply::Failed(fields) => self.inner.append_diagnostic(&format!(
        "mcp tool listing failed: {}",
        reply_status(&fields).unwrap_or("unset status")
      )),
    }
    None
  }

  /// # Errors
  pub async fn mcp_tool_call(
    &self,
    server: &str,
    tool: &str,
    arguments: &Value,
    timeout_ms: u64,
  ) -> Result<Value, McpLaneError> {
    let frame = json!({
        "type": "mcp_call",
        "server": server,
        "tool": tool,
        "arguments": arguments,
        "timeout_ms": timeout_ms,
    });
    let request = || McpLaneRequest::ToolCall {
      server: server.to_owned(),
      tool: tool.to_owned(),
    };
    self.mcp_lane(frame, request, timeout_ms).await
  }

  /// # Errors
  #[tracing::instrument(level = "debug", skip(self))]
  pub async fn mcp_resource(
    &self,
    server: &str,
    request: McpResource<'_>,
    timeout_ms: u64,
  ) -> Result<Value, McpLaneError> {
    let mut frame = json!({
        "type": "mcp_resource",
        "server": server,
        "timeout_ms": timeout_ms,
    });
    match request {
      McpResource::List => {}
      McpResource::Read { uri } => frame["uri"] = json!(uri),
    }
    let request = || McpLaneRequest::Resource {
      server: server.to_owned(),
    };
    self.mcp_lane(frame, request, timeout_ms).await
  }

  #[tracing::instrument(level = "debug", skip(self, frame, request))]
  async fn mcp_lane(
    &self,
    mut frame: Value,
    request: impl FnOnce() -> McpLaneRequest,
    timeout_ms: u64,
  ) -> Result<Value, McpLaneError> {
    if !self.is_running() {
      return Err(McpLaneError::NotRunning);
    }
    let bound_ms = timeout_ms.saturating_add(MCP_STATUS_SETTLE_MARGIN_MS);
    let reply = self
      .inner
      .lane_request(bound_ms, |id| {
        frame["id"] = json!(id);
        frame
      })
      .await;
    match reply {
      LaneReply::Success(mut fields) => {
        Ok(fields.get_mut("result").map_or(Value::Null, Value::take))
      }
      LaneReply::Unreachable(source) => Err(McpLaneError::Unreachable {
        request: request(),
        source,
      }),
      LaneReply::TimedOut | LaneReply::Stopped => Err(McpLaneError::Unsettled {
        request: request(),
        bound_ms,
      }),
      LaneReply::Failed(fields) => Err(
        if let Some(message) = fields.get("error").and_then(Value::as_str) {
          McpLaneError::Failed {
            message: message.to_owned(),
          }
        } else {
          McpLaneError::Status {
            request: request(),
            status: reply_status(&fields).map(str::to_owned),
          }
        },
      ),
    }
  }

  /// # Errors
  #[tracing::instrument(level = "debug", skip(self, args))]
  pub async fn remote_call(
    &self,
    module: &str,
    function: &str,
    args: &Value,
    timeout_ms: u64,
  ) -> Result<Value, RemoteCallError> {
    if !self.is_running() {
      return Err(RemoteCallError::NotRunning);
    }
    let bound_ms = timeout_ms.saturating_add(REMOTE_CALL_SETTLE_MARGIN_MS);
    let reply = self
      .inner
      .lane_request(bound_ms, |id| {
        let mut frame = Request::Call {
          module: module.to_owned(),
          function: function.to_owned(),
          args: args.clone(),
          timeout_ms,
        }
        .to_json();
        frame["id"] = json!(id);
        frame
      })
      .await;
    let timeout = || RemoteCallError::Timeout {
      function: function.to_owned(),
      timeout_ms,
    };
    match reply {
      LaneReply::Success(mut fields) => {
        Ok(fields.get_mut("result").map_or(Value::Null, Value::take))
      }
      LaneReply::Unreachable(error) => Err(RemoteCallError::Unreachable(error)),
      LaneReply::Stopped => Err(RemoteCallError::Stopped),
      LaneReply::TimedOut => Err(timeout()),
      LaneReply::Failed(fields) => Err(match fields.get("reason").and_then(Value::as_str) {
        Some("timeout") => timeout(),
        Some("unknown") => RemoteCallError::Unknown {
          function: function.to_owned(),
        },
        Some(_) | None => RemoteCallError::Failed {
          function: function.to_owned(),
          message: fields
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the kernel gave no error text")
            .to_owned(),
        },
      }),
    }
  }

  /// # Errors
  pub async fn shutdown(&self, opts: KernelShutdownOptions) -> anyhow::Result<bool> {
    let Some(slot) = self.inner.begin_shutdown().await else {
      return Ok(false);
    };
    let inner = Arc::clone(&self.inner);
    let result = tokio::spawn(async move {
      let performed = inner.perform_shutdown(opts).await;
      slot.finish(None);
      slot.clear_if_current(&inner.shutdown_memo);
      performed
    })
    .await
    .unwrap_or(false);
    lock(&self.inner.guarded).teardown_in_flight -= 1;
    Ok(result)
  }

  /// # Errors
  pub async fn restart(&self) -> anyhow::Result<()> {
    if lock(&self.inner.guarded).flushing_snapshot_for_dispose {
      return Err(anyhow!("Kernel is shutting down"));
    }
    let _queue_guard = self.inner.execution_queue.lock().await;
    let performed = self.shutdown(KernelShutdownOptions::default()).await?;
    if !performed {
      return Ok(());
    }
    lock(&self.inner.guarded).state = KernelState::Idle;
    lock(&self.inner.guarded).kernel_stderr.clear();
    self.start(KernelStartOptions::default()).await
  }

  pub fn kill(&self) {
    self.inner.kill();
  }
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn startup_worker_panic_settles_waiters_and_allows_retry() {
  struct PanicOnDrop;

  impl Drop for PanicOnDrop {
    fn drop(&mut self) {
      panic!("startup worker fault");
    }
  }

  let manager = ReplKernelManager::new(KernelManagerOptions::default());
  lock(&manager.inner.guarded).state = KernelState::Running;
  let fault = PanicOnDrop;
  let owner = manager.start(KernelStartOptions {
    signal: Some(AbortSignal::new()),
    on_bootstrap_progress: Some(Arc::new(move |_| {
      let _ = &fault;
    })),
  });
  tokio::pin!(owner);
  assert!(futures::poll!(&mut owner).is_pending());
  let waiter = manager.start(KernelStartOptions::default());
  tokio::pin!(waiter);
  assert!(futures::poll!(&mut waiter).is_pending());
  let (owner, waiter) = tokio::time::timeout(Duration::from_secs(1), async {
    tokio::join!(owner, waiter)
  })
  .await
  .expect("both callers settle");
  let error = owner.expect_err("worker panic").to_string();
  assert!(error.contains("startup worker fault"));
  assert_eq!(waiter.expect_err("shared failure").to_string(), error);
  assert!(lock(&manager.inner.start_memo).is_none());
  manager
    .start(KernelStartOptions::default())
    .await
    .expect("fresh startup");
}

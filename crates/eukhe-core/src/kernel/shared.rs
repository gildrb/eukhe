//! Shared constants, result shapes, and host-bridge types for the kernel layer.
//!
//! Ported from `core/kernel/shared.ts`.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eukhe_types::job::JobId;
use serde_json::Value;

use crate::kernel::bootstrap::KernelPythonSkill;

/// Lock a mutex, surviving poisoning: the guarded state is plain data, and a
/// panicked reader must not cascade into an unusable kernel.
pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The last `max_chars` Unicode scalars of `text`, never splitting a
/// character; a shorter text is returned whole.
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

/// The type a host request payload names: its `type`, when it is a
/// non-empty string. A frame without one is malformed for the gate, and
/// the handler refuses it.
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
/// After a graceful teardown phase fails, the kernel's process group gets
/// SIGTERM, then this long to exit before SIGKILL.
pub const KERNEL_TERM_GRACE_MS: u64 = 2_000;
/// After SIGKILL, the teardown waits this long for the exit it reports.
pub const KERNEL_KILL_VERIFY_MS: u64 = 1_000;
// The longest kernel teardown (the snapshot flush, the host-request drain,
// the shutdown send, its reply, the exit wait, then SIGTERM and SIGKILL)
// is derived from the values above by the compiled core (`eukhe-daemon`
// `timeouts::derived`; laws `timeouts_ffi_answers`,
// `timeouts_ffi_malformed_unless_request`).
/// Restore deserializes everything a snapshot serializes: bounded like the repair step.
pub const RESTORE_EXECUTION_TIMEOUT_MS: u64 = 30_000;
/// The provisioner's runtime bootstrap imports the runtime and skills in one
/// cell: bounded like the restore step, so a lost bootstrap frame fails the
/// boot loudly instead of parking it forever. Shrunk in test builds so the
/// regression test does not wait out the production bound.
#[cfg(not(test))]
pub const BOOTSTRAP_EXECUTION_TIMEOUT_MS: u64 = 30_000;
#[cfg(test)]
pub const BOOTSTRAP_EXECUTION_TIMEOUT_MS: u64 = 500;
/// How long an aborted request may take to honor the interrupt before the
/// kernel's process group is killed.
pub const KERNEL_ABORT_GRACE_MS: u64 = 1_000;
pub const MAX_LATE_SENT_AGENT_MESSAGE_HANDLERS: usize = 256;

/// Host memory ceiling for unattributed background output buffered between
/// and during cells: nobody consumes it while it waits, so the rest is
/// dropped and counted ([`BackgroundOutput::dropped_bytes`]).
pub const MAX_BACKGROUND_OUTPUT_CHARS: usize = 64 * 1024;

pub const MAX_KERNEL_STDERR_CHARS: usize = 8 * 1024;

/// The `factory_activity` out-of-band frame's action vocabulary, mirroring
/// the kernel executor's `ACTIVITY_ACTIONS` (the `/factory` view's bridge).
pub const FACTORY_ACTIVITY_ACTIONS: [&str; 6] =
    ["graph", "status", "watch", "run", "stop", "resume"];

/// Upper bound on one `factory_activity` watch's `timeoutMs` (the kernel
/// caps its own at 60s; the host bridge pins the view's polling cadence
/// lower). Mirrors the kernel's `ACTIVITY_TIMEOUT_MS_CAP` for the preflight.
pub const FACTIVITY_WATCH_TIMEOUT_MS_CAP: u64 = 60_000;

/// Fixed settle bound for one `factory_activity` request (a watch adds its
/// own declared timeout on top, plus this margin for the executor's work).
pub const FACTIVITY_SETTLE_TIMEOUT_MS: u64 = 5_000;
pub const MAX_KERNEL_STDERR_LOG_BYTES: u64 = 5 * 1024 * 1024;
pub const KERNEL_STDERR_LOG_BUDGET_MARKER: &str = "[stderr log budget exhausted]\n";

/// Hard ceiling on a single attachment's base64 payload, a defensive guard
/// against a runaway direct display emit. The `attach-image` skill caps its own
/// images well under this, so a skill-produced attachment is never dropped
/// here — only a non-skill emit can hit this.
pub const MAX_ATTACHMENT_DATA_CHARS: usize = 10_000_000;

/// MIME tag the `attach-image` skill emits media payloads under.
pub const ATTACHMENT_DISPLAY_MIME: &str = "application/vnd.eukhe.attachment+json";
/// MIME tag the `agent-message` skill emits after sending a message.
pub const AGENT_MESSAGE_DISPLAY_MIME: &str = "application/vnd.eukhe.agent-message+json";
/// Internal lifetime notices, consumed before user display rendering.
pub const BASH_ACTIVITY_DISPLAY_MIME: &str = "application/vnd.eukhe.bash-activity+json";
/// One `bash()` call's command text (capped) and non-blank line count.
pub const BASH_COMMAND_DISPLAY_MIME: &str = "application/vnd.eukhe.bash-command+json";

pub const EXECUTE_STATUS_OK: &str = "ok";
pub const EXECUTE_STATUS_ERROR: &str = "error";
pub const EXECUTE_STATUS_ABORTED: &str = "aborted";
pub const EXECUTE_STATUS_KILLED: &str = "killed";

/// Execution status of one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecuteStatus {
    #[default]
    Ok,
    Error,
    /// The request honored the abort's interrupt.
    Aborted,
    /// The request ignored the abort's interrupt past
    /// [`KERNEL_ABORT_GRACE_MS`]: the kernel's process group was killed, so
    /// the request's effects are unknown and the namespace is gone.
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

/// Stream a streamed chunk belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamName {
    Stdout,
    Stderr,
}

/// Callback receiving streamed output chunks as they arrive.
pub type StreamCallback = Arc<dyn Fn(&str, StreamName) + Send + Sync>;

/// Where a request's stdout and stderr go.
#[derive(Clone, Default)]
pub enum OutputSink {
    /// Kept in full on the result's `stdout` and `stderr`.
    #[default]
    Retain,
    /// Handed to the callback chunk by chunk, in arrival order. The
    /// consumer owns them: the result's `stdout` and `stderr` stay empty.
    Forward(StreamCallback),
}

/// Output that arrived without the cell's id (user threads, other cells'
/// leftovers, raw fd writes), up to [`MAX_BACKGROUND_OUTPUT_CHARS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundOutput {
    pub text: String,
    /// Bytes past the ceiling, dropped.
    pub dropped_bytes: usize,
    /// Line breaks in the dropped bytes.
    pub dropped_newlines: usize,
}

/// Fires when the kernel's last live background `bash()` handle settles
/// (its activity track empties or the kernel tears down), so owed
/// continuations can resume (TS `KernelManagerOptions.onBackgroundWorkSettled`).
pub type BackgroundWorkSettledCallback = Arc<dyn Fn() + Send + Sync>;

/// Callback receiving an agent message sent late by the kernel.
pub type LateSentAgentMessageCallback = Arc<dyn Fn(KernelSentAgentMessage) + Send + Sync>;

/// One media attachment, captured from an [`ATTACHMENT_DISPLAY_MIME`] display payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelAttachment {
    pub mime_type: String,
    /// base64-encoded bytes.
    pub data: String,
    /// Source path, surfaced to the TUI renderer.
    pub path: Option<String>,
}

/// A delivery receipt for one agent message sent from the kernel.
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
    /// The wire form (TS `KernelSentAgentMessage`): `id`, `message`,
    /// `deliveryStatus`, `receiverRole` when present, and the `target`
    /// endpoint (`sessionName` only when present).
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

/// The `bash()` commands one cell started, summarized for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelBashCommands {
    pub first: String,
    pub count: usize,
    pub lines: usize,
}

/// A kernel error reported by a failed cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelError {
    pub ename: String,
    pub evalue: String,
    pub traceback: Vec<String>,
}

/// Result of executing one cell.
#[derive(Debug, Clone)]
pub struct ExecuteResult {
    pub stdout: String,
    pub stderr: String,
    /// Text of the cell's trailing expression value, if the cell produced one.
    pub result: Option<String>,
    /// Media attachments emitted via display events, in order.
    pub attachments: Option<Vec<KernelAttachment>>,
    /// Agent messages sent from this cell, in order.
    pub sent_agent_messages: Option<Vec<KernelSentAgentMessage>>,
    /// The `bash()` commands this cell started, summarized for display.
    pub bash_commands: Option<KernelBashCommands>,
    pub background_output: Option<BackgroundOutput>,
    pub status: ExecuteStatus,
    pub error: Option<KernelError>,
    pub duration_ms: u64,
}

/// Options for one `execute` call.
#[derive(Default)]
pub struct ExecuteOptions {
    /// Aborting interrupts the kernel out-of-band.
    pub signal: Option<crate::kernel::cancellation::AbortSignal>,
    pub output: OutputSink,
    /// Receives agent messages the kernel reports after the cell settled.
    pub on_late_sent_agent_message: Option<LateSentAgentMessageCallback>,
    /// Synthetic host cell (snapshot/restore/list); excluded from lastCellCode attribution.
    pub internal: bool,
    /// The protocol repair's own request; exempt from waiting on the repair it belongs to.
    pub protocol_repair: bool,
    /// The durable tool call executing this cell. Host requests the cell
    /// sends while it runs carry it to a [`KernelHostDispatch`].
    pub call: Option<KernelCallContext>,
    /// The job this cell becomes when its call detaches at the blocking
    /// budget (ADR 0010).
    pub job: Option<CellJob>,
}

impl ExecuteOptions {
    /// The cell's call already settled (its job detached at the blocking
    /// budget): nothing holds the cell any more.
    #[must_use]
    pub(crate) fn call_detached(&self) -> bool {
        self.job.as_ref().is_some_and(CellJob::is_detached)
    }
}

/// The job identity of a cell whose call may detach at the runtime's
/// blocking budget. Once [`CellJob::detach`]ed, the call has settled: the
/// cell's host requests no longer carry it, and the manager reports the
/// cell as a pending job until its execution resolves.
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

    /// The cell's call settled `detached`; the cell keeps running.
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

/// The durable tool call (`python` invocation) that runs a kernel cell.
pub type KernelCallContext = Arc<dyn eukhe_durable::harness::types::ToolExecutionApi>;

/// A typed request from Python code running in the kernel to the host.
#[derive(Debug, Clone)]
pub struct HostRequestPayload {
    /// The request payload with `cellSourceCode` merged in when known.
    pub data: Value,
    /// Source of the cell that triggered the request, when attributable.
    pub cell_source_code: Option<String>,
}

/// One host request as a [`KernelHostDispatch`] receives it: the request
/// type, the payload with `cellSourceCode` merged in when known, the cell
/// source on its own, the durable call running the requesting cell
/// (`None` when no cell is active, e.g. a detached task after its cell
/// settled), and that cell's stop signal ([`ExecuteOptions::signal`]) when
/// the cell itself (its code or a task it created) sent the request.
#[derive(Clone)]
pub struct KernelHostRequest {
    pub request_type: String,
    pub data: Value,
    pub cell_source_code: Option<String>,
    pub call: Option<KernelCallContext>,
    pub signal: Option<crate::kernel::cancellation::AbortSignal>,
}

/// Answers kernel host requests per request, looking the handler up at
/// dispatch time. Installed with [`HostRequestHandlers::with_dispatch`], it
/// replaces the static handler map: implementations resolve
/// `request.request_type` against their own registry and answer
/// [`host_request_unavailable`] for an unknown type.
pub trait KernelHostDispatch: Send + Sync {
    fn dispatch(&self, request: KernelHostRequest) -> HostHandlerFuture;
    /// Whether `dispatch` has a handler for `request_type`: the kernel's
    /// frame gate refuses a host request of a type it does not serve
    /// before any handler runs. Implementations answer from the same
    /// registry `dispatch` resolves against.
    fn serves(&self, request_type: &str) -> bool;
}

/// The error a session answers for a host request type it does not serve.
#[must_use]
pub fn host_request_unavailable(request_type: &str) -> anyhow::Error {
    anyhow::anyhow!("host request type \"{request_type}\" is not available in this session")
}

pub type HostHandlerFuture = Pin<Box<dyn Future<Output = anyhow::Result<Value>> + Send>>;
pub type HostHandlerFn = Arc<dyn Fn(HostRequestPayload) -> HostHandlerFuture + Send + Sync>;

/// Handles one typed request from Python code running in the kernel.
/// The returned value is delivered verbatim to the Python caller.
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

/// Build a [`HostRequestHandler`] from a closure returning a future.
pub fn host_handler<F, Fut>(f: F) -> HostHandlerFn
where
    F: Fn(HostRequestPayload) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = anyhow::Result<Value>> + Send + 'static,
{
    Arc::new(move |payload| Box::pin(f(payload)) as HostHandlerFuture)
}

/// Host request handlers keyed by request type (e.g. `rlm.run`, `directors.push`),
/// or a per-request dispatch that replaces the map.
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

    /// Handlers answered by `dispatch` per request: the kernel hands every
    /// host request (with its durable call context) to it instead of the map.
    #[must_use]
    pub fn with_dispatch(dispatch: Arc<dyn KernelHostDispatch>) -> Self {
        Self {
            handlers: Arc::default(),
            dispatch: Some(dispatch),
        }
    }

    /// The per-request dispatch, when installed.
    #[must_use]
    pub fn dispatch(&self) -> Option<&Arc<dyn KernelHostDispatch>> {
        self.dispatch.as_ref()
    }

    /// Whether a host request of `request_type` has a handler: the
    /// dispatch's answer when one is installed, else the map's.
    #[must_use]
    pub fn serves(&self, request_type: &str) -> bool {
        match &self.dispatch {
            Some(dispatch) => dispatch.serves(request_type),
            None => self.handlers.contains_key(request_type),
        }
    }

    /// The registered handlers, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &HostHandlerFn)> {
        self.handlers
            .iter()
            .map(|(request_type, handler)| (request_type.as_str(), handler))
    }

    pub fn register(&mut self, request_type: impl Into<String>, handler: HostHandlerFn) {
        let mut map = Arc::try_unwrap(std::mem::take(&mut self.handlers))
            .unwrap_or_else(|shared| (*shared).clone());
        map.insert(request_type.into(), handler);
        self.handlers = Arc::new(map);
    }

    /// Merge another registry into this one; the other registry's entries
    /// (and its dispatch, when it has one) win on key collisions (later
    /// registrations override).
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

/// Where and how to persist the kernel's user namespace so it survives resume.
#[derive(Debug, Clone)]
pub struct KernelSnapshotConfig {
    /// Absolute path for the dill payload.
    pub path: std::path::PathBuf,
    /// Absolute path for the JSON manifest written alongside the payload.
    pub manifest_path: std::path::PathBuf,
    /// Maximum aggregate snapshot size. Default 256 MiB.
    pub max_bytes: Option<u64>,
    /// Maximum serialized size of one variable. Default 16 MiB.
    pub max_variable_bytes: Option<u64>,
    /// Debounce window for the auto-snapshot after a successful execution. Default 1500 ms.
    pub debounce_ms: Option<u64>,
}

/// The credential names a local kernel keeps in its environment
/// (`startup::child_env`, laws (G3)): the variables the user's own MCP
/// config reads a credential from (an HTTP server's `bearerTokenEnvVar`,
/// a stdio server's `{"env": NAME}` references, an `mcp:*` api key in
/// `auth.json` that names a set variable). The kernel's MCP client reads
/// them from its environment. Every other credential name is stripped, and
/// a provider credential is stripped even when kept. Empty by default: the
/// `bash` tool's external steps keep no credential.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeptCredentials(pub(crate) BTreeSet<String>);

impl KeptCredentials {
    #[must_use]
    pub fn new(names: impl IntoIterator<Item = String>) -> Self {
        Self(names.into_iter().collect())
    }
}

/// Options for constructing a [`ReplKernelManager`].
#[derive(Clone, Default)]
pub struct KernelManagerOptions {
    /// Python interpreter with the kernel runtime available. Defaults to the auto-bootstrapped kernel.
    pub python: Option<std::path::PathBuf>,
    pub cwd: Option<std::path::PathBuf>,
    pub env: HashMap<String, String>,
    pub session_id: Option<String>,
    pub host_handlers: HostRequestHandlers,
    pub python_skills: Vec<KernelPythonSkill>,
    /// Fires when the last live background `bash()` handle settles (its
    /// activity track empties or the kernel tears down), so owed
    /// continuations can resume.
    pub on_background_work_settled: Option<BackgroundWorkSettledCallback>,
    /// Persist/revive the user namespace across kernel restarts and session resume.
    pub snapshot: Option<KernelSnapshotConfig>,
    /// Runtime bootstrap re-run on a protocol-repaired kernel so live handles (rlm, bash, skills) exist again.
    pub bootstrap_code: Option<String>,
    /// File receiving the kernel process's stderr, rotated once at each spawn.
    pub stderr_log_path: Option<std::path::PathBuf>,
    /// Where the kernel runs: a local child process (the default) or under
    /// a wrapper (a container, a VM, a remote host).
    pub transport: crate::kernel::transport::KernelTransport,
    /// The credential names a local kernel keeps in its environment.
    pub kept_credentials: KeptCredentials,
}

/// Shutdown options: whether to flush a final namespace snapshot and drain
/// in-flight host requests before tearing the kernel down.
#[derive(Debug, Clone, Copy, Default)]
pub struct KernelShutdownOptions {
    pub snapshot: bool,
    pub drain_host_requests: bool,
}

/// Parse an [`ATTACHMENT_DISPLAY_MIME`] payload. Malformed payloads are
/// tolerantly ignored (`None`); a well-formed payload exceeding
/// [`MAX_ATTACHMENT_DATA_CHARS`] is reported as [`AttachmentParse::Oversized`]
/// so the caller can fail the cell loudly rather than silently dropping the image.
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

/// Marker for an attachment exceeding the size ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachmentOversized;

/// Parse an [`AGENT_MESSAGE_DISPLAY_MIME`] payload, tolerating malformed input.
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
        // TS `KernelSentAgentMessage`: id, message, deliveryStatus, the
        // optional receiverRole, and the target endpoint with the optional
        // sessionName.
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
        // The queued receipt without a role or session name omits both.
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

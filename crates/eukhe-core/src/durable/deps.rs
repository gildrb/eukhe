//! Shared types of the eukhe durable host: what a session opens with
//! ([`SessionConfig`]) and the services its extensions share ([`HostDeps`]).

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use eukhe_ai::models::Models;
use eukhe_durable::harness::types::{Clock, ModelRef, ToolExecutionApi};
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_types::pi_ai::ModelThinkingLevel;
use futures::future::BoxFuture;
use serde_json::Value;

use super::budget::BudgetGate;
use super::children::RlmSubagentHost;
use super::settings::EukheSettings;
use crate::cron::rlm_heartbeat::KernelCronWiring;
use crate::kernel::{HostRequestHandlers, KernelPythonSkill};
use crate::memory::{Memory, MemoryRole};
use crate::resources::LoadedResources;

#[cfg(test)]
#[path = "../../tests/support/kernel_runtime.rs"]
mod kernel_runtime;

/// The session that spawned a child session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentLink {
    /// The parent session's id.
    pub session_id: String,
    /// The parent's `eukhe.rlm.child` durable task that owns this session,
    /// when a durable parent spawned it.
    pub task_id: Option<String>,
    /// Human-readable parent name for the child prompt doctrine.
    pub agent_name: Option<String>,
    /// The parent's in-flight model request the spawn anchored to (TS
    /// `spawnedByRequestId`): the child's semantic-edge ledger registers
    /// with it.
    pub spawned_by_request_id: Option<String>,
}

/// Where a session sits in the RLM tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionRole {
    /// 0 for top-level sessions.
    pub rlm_depth: u32,
    /// Deepest depth a descendant may reach.
    pub rlm_max_depth: u32,
    /// The spawning session; `None` for top-level sessions.
    pub parent: Option<ParentLink>,
    /// Main's worker (`sessionShape` `main-worker`): a child with a chat of
    /// its own, kept as a top-level session keeps its chat (it never reads
    /// main's), and the worker doctrine.
    pub worker: bool,
    /// The session's place in the agent tree, from its spawn; `None`: a
    /// session outside the tree (a top-level session, an older child).
    pub tree: Option<eukhe_types::daemon::agent_tree::TreePlace>,
}

impl SessionRole {
    /// Whether this session has the chat memory (its own chat): every
    /// top-level session, and main's worker.
    #[must_use]
    pub fn has_chat_memory(&self) -> bool {
        self.is_root() || self.worker
    }

    /// Whether this is a top-level session.
    #[must_use]
    pub fn is_root(&self) -> bool {
        self.rlm_depth == 0
    }

    /// The chat-memory side of this session: a session with its own chat
    /// (a top-level session, main's worker) logs and renders the settled
    /// view; any other subagent renders once and logs nothing.
    #[must_use]
    pub fn memory_role(&self) -> MemoryRole {
        if self.has_chat_memory() {
            MemoryRole::Root
        } else {
            MemoryRole::Subagent
        }
    }
}

/// How a session works (`sessionShape`, decided when the session opens,
/// before its tool roster is fixed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionShape {
    /// The session does its work itself: every `single` session and every
    /// child.
    Single,
    /// Main: a root session in the `main-worker` shape. It talks to the
    /// user with read-only tools and hands the work to its workers.
    Main,
}

impl SessionShape {
    /// The shape of a session in `role` under `settings`: main when it is
    /// a root and its `sessionShape` is `main-worker`.
    #[must_use]
    pub fn of(role: &SessionRole, settings: &crate::settings::SettingsManager) -> Self {
        if role.is_root() && settings.is_main_worker_shape() {
            Self::Main
        } else {
            Self::Single
        }
    }
}

/// How long the session's host keeps it open: whether the session may
/// start model work of its own once its runs settle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionHost {
    /// The host keeps the session open between runs (the daemon worker,
    /// rpc mode): the compact-trigger auto-refine review runs once the
    /// conversation is idle.
    Resident,
    /// The host closes the session once its runs settle (print and json
    /// mode): the session starts no model request at an idle boundary,
    /// since the exit right after the answer would abandon it after its
    /// prompt was paid for.
    EndsWithRuns,
}

/// What an open does with the run its storage left unfinished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredWork {
    /// Resume it where it stopped.
    Resume,
    /// End it without running it again: its host already ended it (the
    /// daemon killed a worker that hung in it, or gave up on one that kept
    /// crashing in it). The main conversation's ordinary scope is aborted
    /// before scheduling resumes, so no model request or tool of it runs
    /// again; the tasks' abort hooks settle them.
    Stop,
}
/// Where a session's durable records live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionStorage {
    /// Durable JSONL storage in `dir` (`<sessions_dir>/<session-id>/`).
    /// A legacy `<sessions_dir>/<session-id>.jsonl` next to a missing `dir`
    /// is imported before the first open.
    Jsonl {
        dir: PathBuf,
        /// Flush sidecars before each main-log marker (eukhe syncs every row).
        fsync: bool,
    },
    /// Process memory only (no-session mode, tests).
    Memory,
}

/// Inputs of the system prompt that are not derived from the conversation.
#[derive(Clone, Debug, Default)]
pub struct PromptConfig {
    /// `--system-prompt` or `--system-prompt-file`: replaces the layered
    /// static prefix (overrides the discovered `SYSTEM.md`).
    pub custom_system_prompt: Option<crate::resources::SystemPromptInput>,
    /// `--append-system-prompt` and `--append-system-prompt-file`, in
    /// order: appended after every other section (override the discovered
    /// `APPEND_SYSTEM.md`).
    pub append_system_prompt: Vec<crate::resources::SystemPromptInput>,
    /// Additional guideline bullets.
    pub guidelines: Vec<String>,
    /// Enabled generic MCP servers (merged with the settings' persistent ones).
    pub generic_mcp_servers: Vec<String>,
    /// `Some(false)` disables subagent spawning.
    pub allow_recursion: Option<bool>,
    /// Extra skill paths.
    pub additional_skill_paths: Vec<String>,
    /// Extra prompt-template paths.
    pub additional_prompt_paths: Vec<String>,
    /// Force-exclude patterns for built-in skills.
    pub extra_builtin_skill_overrides: Vec<String>,
    /// `--no-skills`: no skill discovery (agent dir, project, settings,
    /// packages, bundled); the extra skill paths still load.
    pub no_skills: bool,
    /// `--no-prompt-templates`: no prompt-template discovery; the extra
    /// prompt-template paths still load.
    pub no_prompt_templates: bool,
    /// `--no-context-files`: no `AGENTS.md`/`CLAUDE.md` discovery.
    pub no_context_files: bool,
}

/// A requested model as the CLI takes it: `--provider` (optional) and
/// `--model` (an id, `provider/id`, a pattern, optionally `:level`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRequest {
    pub provider: Option<String>,
    pub pattern: String,
}

impl From<ModelRef> for ModelRequest {
    fn from(model: ModelRef) -> Self {
        Self {
            provider: Some(model.provider),
            pattern: model.model_id,
        }
    }
}

/// Receives every text delta a compaction summary streams while it
/// generates (the daemon's live `compaction_summary_delta` seam; the old
/// engine's `set_compaction_summary_sink`). Fire-and-forget: emissions
/// never gate the compaction.
pub type SummaryDeltaSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Receives an agent message the kernel reports after its `python` cell
/// settled (TS `onLateSentAgentMessage`), with the id of the tool call that
/// ran the cell. The daemon worker surfaces it as the
/// `python_sent_agent_message` session event.
pub type LateAgentMessageSink =
    Arc<dyn Fn(&str, crate::kernel::shared::KernelSentAgentMessage) + Send + Sync>;

/// Receives every accepted `rlm.progress.note` of this session (the note
/// text, its acceptance time in ms). The daemon worker keeps the latest
/// one for its roster `note`.
pub type ProgressNoteSink = Arc<dyn Fn(&str, f64) + Send + Sync>;

/// Receives every job of this session that settled after its call stopped
/// blocking the turn (a detached `python` cell, ADR 0010). The daemon
/// worker admits it through its one job-settled wake; `None` drops it.
/// The sink holds the [`NoticeAdmission`](crate::durable::jobs::NoticeAdmission)
/// until the notice is queued on the conversation (or refused): until
/// then a `jobs.wait` counts it as a queued input.
pub type JobSettledSink =
    Arc<dyn Fn(eukhe_types::job::JobSettled, crate::durable::jobs::NoticeAdmission) + Send + Sync>;

/// Asks the editor attached through ACP whether one irreversible effect
/// may run (spec I12; `editor_permission`): the daemon worker sends the
/// question to its editor clients (a subagent's goes to its root's) and
/// answers the editor's verdict. With no editor attached, or when it
/// detaches unanswered, the answer is [`EditorVerdict::Allow`].
///
/// [`EditorVerdict::Allow`]: eukhe_types::effects::EditorVerdict::Allow
pub type EditorPermissionSink = Arc<
    dyn Fn(
            eukhe_types::effects::EditorPermissionRequest,
        ) -> BoxFuture<'static, eukhe_types::effects::EditorVerdict>
        + Send
        + Sync,
>;

/// What an eukhe session opens with.
#[derive(Clone)]
pub struct SessionConfig {
    /// `~/.eukhe` (or `$EUKHE_CODING_AGENT_DIR`).
    pub agent_dir: PathBuf,
    /// The session's working directory.
    pub cwd: PathBuf,
    /// `UUIDv7` session id.
    pub session_id: String,
    pub storage: SessionStorage,
    pub role: SessionRole,
    /// Which agent the session is in the cvar layers: its inherited family
    /// and profile files (the root agent `main` by default).
    pub cvar_agent: super::cvar_agent::CvarAgent,
    /// Model of a new root conversation; `None` resolves the settings default.
    pub model: Option<ModelRequest>,
    /// Thinking level of a new root conversation; `None` resolves the
    /// settings default.
    pub thinking: Option<ModelThinkingLevel>,
    /// Chat memory (`OptChat`); `None` keeps a classic continuing conversation.
    pub memory: Option<Memory>,
    /// Daemon child-session host backing `rlm.*`.
    pub children: Option<Arc<dyn RlmSubagentHost>>,
    pub prompt: PromptConfig,
    /// Model collection; `None` builds it from eukhe auth and `models.json`.
    /// A supplied collection (the in-memory faux seams) may be shared: the
    /// session serves its provider rows through a session-local collection.
    pub models: Option<Models>,
    /// Shared MCP manager (the daemon worker's); `None` builds one.
    pub mcp: Option<Arc<Mutex<crate::mcp::McpManager>>>,
    /// Harness clock (ms since the epoch); `None` uses the system clock.
    pub now: Option<Clock>,
    /// The provider admission authority the session's model requests ask
    /// (the daemon worker's supervisor link); `None` uses this process's
    /// shared in-process authority ([`crate::admission::local_admission`]).
    pub admission: Option<crate::admission::AdmissionHandle>,
    /// The session's admission state (the daemon's roster `admission`);
    /// `None` drops it.
    pub admission_state: Option<super::admission_gate::AdmissionStateSink>,
    /// Live compaction-summary deltas (the daemon's TUI block); `None`
    /// keeps the one-shot completion.
    pub summary_delta: Option<SummaryDeltaSink>,
    /// The embedding's kernel cron wiring (the daemon worker's store).
    pub cron: Option<KernelCronWiring>,
    /// The embedding's extra kernel host handlers (daemon message/observe
    /// bridges); handlers registered in [`HostRequestRegistry`] win on
    /// collisions.
    pub extra_host_handlers: Option<HostRequestHandlers>,
    /// Late kernel agent messages (the daemon's session event); `None`
    /// drops them.
    pub late_agent_message: Option<LateAgentMessageSink>,
    /// Accepted progress notes (the daemon's roster note); `None` drops
    /// them.
    pub progress_note: Option<ProgressNoteSink>,
    /// Settled detached jobs (the daemon's job-settled wake); `None` drops
    /// them.
    pub job_settled: Option<JobSettledSink>,
    /// Asked before an irreversible effect runs (a `bash` step, a
    /// document access, an MCP call); `None`: nothing asks, every effect
    /// runs.
    pub editor_permission: Option<EditorPermissionSink>,
    /// How a subagent's irreversible effects reach its root's ledger;
    /// `None`: the session is a root and records in its own.
    pub ran_effect_relay: Option<super::ran_effects::RanEffectRelay>,
    /// Each root run's end-of-run report (spec I6); `None` drops it (the
    /// ledger keeps every effect either way).
    pub run_report: Option<super::ran_effects::RunReportSink>,
    /// Boot the main conversation's Python kernel in the background at open
    /// (TS `createDefaultRuntimeFactory`'s `prewarmIpythonKernel: true`):
    /// honored for top-level sessions only (the TS `rlmDepth === 0` gate),
    /// so subagents keep the lazy first-call start. The daemon leaves it
    /// off. A resumed conversation with a namespace snapshot prewarms
    /// regardless.
    pub prewarm_kernel: bool,
    /// The kernel interpreter; `None` resolves the `EUKHE_KERNEL_PYTHON`
    /// override or Eukhe's pinned Python (`~/.eukhe/kernel`). Tests set
    /// this checkout's runtime so no test touches the user's home.
    pub kernel_python: Option<PathBuf>,
    /// How long the host keeps the session open.
    pub host: SessionHost,
    /// What the open does with the run its storage left unfinished.
    pub stored_work: StoredWork,
    /// The kind of run the session's first effect starts when it has no
    /// budget (interactive; a `-p` run headless, an embedding sdk).
    pub run_kind: eukhe_types::budget::RunKind,
    /// The desktop the computer tools reach (this machine's by default).
    pub desktop: super::computer::DesktopPort,
}

impl SessionConfig {
    /// A top-level session with defaults for every optional input.
    #[must_use]
    pub fn new(
        agent_dir: impl Into<PathBuf>,
        cwd: impl Into<PathBuf>,
        session_id: impl Into<String>,
        storage: SessionStorage,
    ) -> Self {
        Self {
            agent_dir: agent_dir.into(),
            cwd: cwd.into(),
            session_id: session_id.into(),
            storage,
            role: SessionRole::default(),
            cvar_agent: super::cvar_agent::CvarAgent::Root,
            model: None,
            thinking: None,
            memory: None,
            summary_delta: None,
            children: None,
            prompt: PromptConfig::default(),
            models: None,
            mcp: None,
            now: None,
            admission: None,
            admission_state: None,
            cron: None,
            extra_host_handlers: None,
            late_agent_message: None,
            progress_note: None,
            job_settled: None,
            editor_permission: None,
            ran_effect_relay: None,
            run_report: None,
            prewarm_kernel: false,
            host: SessionHost::Resident,
            stored_work: StoredWork::Resume,
            run_kind: eukhe_types::budget::RunKind::Interactive,
            desktop: super::computer::DesktopPort::System,
            #[cfg(test)]
            kernel_python: Some(kernel_runtime::kernel_python()),
            #[cfg(not(test))]
            kernel_python: None,
        }
    }
}

/// The open Harness and its root conversation, set right after
/// `Harness::open` and cleared when the session closes (the cell must not
/// keep a closed Harness alive: extensions hold [`HostDeps`]).
#[derive(Clone, Default)]
pub struct HarnessCell {
    inner: Arc<Mutex<Option<(Harness, Conversation)>>>,
}

impl HarnessCell {
    /// The open Harness, or `None` before open and after close.
    #[must_use]
    pub fn get(&self) -> Option<Harness> {
        self.lock().as_ref().map(|(harness, _)| harness.clone())
    }

    /// The root conversation, or `None` before open and after close.
    #[must_use]
    pub fn root(&self) -> Option<Conversation> {
        self.lock().as_ref().map(|(_, root)| root.clone())
    }

    /// The open Harness.
    ///
    /// # Errors
    ///
    /// `Harness is closed` before open and after close.
    pub fn require(&self) -> SessionResult<Harness> {
        self.get()
            .ok_or_else(|| SessionError::error("Harness is closed"))
    }

    pub(crate) fn set(&self, harness: Harness, root: Conversation) {
        *self.lock() = Some((harness, root));
    }

    pub(crate) fn clear(&self) {
        self.lock().take();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<(Harness, Conversation)>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The closing gate of the parent submissions a session's background work
/// makes on its own (a child's report). A close aborts the parent's run
/// before it closes the Harness, and that abort withdraws the parent's
/// queued inputs; an input admitted after it would start a run on the
/// closing session that outlives the abort. A child's report therefore
/// admits through [`SessionClosing::admit`], and once the close began it
/// stays owed to the reopened session. The compact-trigger auto-refine
/// round admits through it too: a close waits for the round's model
/// requests instead of abandoning them, and a closing session starts none.
#[derive(Clone, Default)]
pub(crate) struct SessionClosing {
    closing: Arc<tokio::sync::RwLock<bool>>,
}

impl SessionClosing {
    /// Refuse every later admission. Resolves once the admissions already
    /// underway resolved, so an abort that follows withdraws what they
    /// queued. Idempotent.
    pub(crate) async fn begin(&self) {
        *self.closing.write().await = true;
    }

    /// Start and await `admission` unless the close began (`None`); a close
    /// that begins meanwhile waits until it resolves. `admission` starts
    /// here, under the gate: a Harness call starts its work when called,
    /// not when its future is first polled.
    pub(crate) async fn admit<F: Future>(
        &self,
        admission: impl FnOnce() -> F,
    ) -> Option<F::Output> {
        let closing = self.closing.read().await;
        if *closing {
            return None;
        }
        Some(admission().await)
    }

    /// Whether the close began: an abort the close makes always follows
    /// its begin, so the end of a run that abort cut reads `true`.
    pub(crate) async fn begun(&self) -> bool {
        *self.closing.read().await
    }
}

/// One kernel host request, with the durable tool call executing the cell
/// that sent it.
#[derive(Clone)]
pub struct HostCall {
    /// The request payload (`cellSourceCode` merged in when known).
    pub data: Value,
    /// Source of the cell that sent the request, when attributable.
    pub cell_source_code: Option<String>,
    /// The `python` tool call running the cell; `None` outside a tool call.
    pub call: Option<Arc<dyn ToolExecutionApi>>,
    /// The stop signal of the cell `call` runs (its abort, see
    /// [`crate::kernel::shared::ExecuteOptions::signal`]) when that cell
    /// sent the request; `None` otherwise.
    pub signal: Option<crate::kernel::cancellation::AbortSignal>,
}

/// Handles one kernel host request type; the value reaches the Python caller.
pub type HostCallHandler =
    Arc<dyn Fn(HostCall) -> BoxFuture<'static, anyhow::Result<Value>> + Send + Sync>;

/// Kernel host-request handlers by request type (`rlm.run`, `directors.push`,
/// ...). Extensions register at construction; the kernel dispatch looks a
/// handler up per request. A later registration of a type replaces the
/// earlier one.
#[derive(Clone, Default)]
pub struct HostRequestRegistry {
    handlers: Arc<Mutex<HashMap<String, HostCallHandler>>>,
}

impl HostRequestRegistry {
    pub fn register(&self, request_type: impl Into<String>, handler: HostCallHandler) {
        self.lock().insert(request_type.into(), handler);
    }

    #[must_use]
    pub fn get(&self, request_type: &str) -> Option<HostCallHandler> {
        self.lock().get(request_type).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, HostCallHandler>> {
        self.handlers.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The open session handed to services started at open.
#[derive(Clone)]
pub struct OpenedSession {
    pub harness: Harness,
    pub root: Conversation,
    /// The user-facing conversation at open (the root unless a fork or tree
    /// move made another conversation the main).
    pub main: Conversation,
    pub deps: Arc<HostDeps>,
    /// What the open does with the run its storage left unfinished
    /// ([`SessionConfig::stored_work`]).
    pub stored_work: StoredWork,
}

/// Stops a service; awaited by `EukheSession::close` before the Harness
/// closes, in reverse start order.
pub type ServiceStop = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

/// Starts a service (e.g. the `OptChat` post-commit logger) once the Harness
/// and root conversation are open, before scheduling resumes. `None` when
/// the service has nothing to stop.
pub type ServiceStart =
    Box<dyn FnOnce(OpenedSession) -> BoxFuture<'static, SessionResult<Option<ServiceStop>>> + Send>;

/// Services shared by the eukhe extensions of one session.
pub struct HostDeps {
    pub agent_dir: PathBuf,
    pub cwd: PathBuf,
    pub session_id: String,
    pub(crate) claims: Arc<super::claims::Claims>,
    /// The durable storage directory; `None` for memory storage.
    pub storage_dir: Option<PathBuf>,
    pub role: SessionRole,
    /// [`SessionShape::of`] at open: fixes the tool roster.
    pub shape: SessionShape,
    /// eukhe settings, re-read when the settings files change.
    pub settings: Arc<EukheSettings>,
    pub models: Models,
    pub memory: Option<Memory>,
    pub children: Option<Arc<dyn RlmSubagentHost>>,
    pub prompt: PromptConfig,
    /// Live compaction-summary deltas (the daemon's TUI block).
    pub summary_delta: Option<SummaryDeltaSink>,
    /// Resources loaded at open (skills, context files, `SYSTEM.md`, prompt
    /// templates).
    pub resources: Arc<LoadedResources>,
    /// Enabled generic MCP servers: the configured ones plus the persistent
    /// servers from settings, in that order, deduplicated.
    pub generic_mcp_servers: Vec<String>,
    pub mcp: Arc<Mutex<crate::mcp::McpManager>>,
    /// Python skills the project trust admits into the kernel.
    pub python_skills: Vec<KernelPythonSkill>,
    pub cron: Option<KernelCronWiring>,
    pub extra_host_handlers: Option<HostRequestHandlers>,
    pub late_agent_message: Option<LateAgentMessageSink>,
    pub progress_note: Option<ProgressNoteSink>,
    pub job_settled: Option<JobSettledSink>,
    /// [`SessionConfig::editor_permission`].
    pub editor_permission: Option<EditorPermissionSink>,
    /// [`SessionConfig::ran_effect_relay`].
    pub ran_effect_relay: Option<super::ran_effects::RanEffectRelay>,
    /// [`SessionConfig::run_report`].
    pub run_report: Option<super::ran_effects::RunReportSink>,
    /// [`SessionConfig::prewarm_kernel`].
    pub prewarm_kernel: bool,
    /// [`SessionConfig::kernel_python`].
    pub kernel_python: Option<PathBuf>,
    /// Why the kernel cannot start, probed at open
    /// ([`super::rlm::kernel_unavailable_notice`]); `Some` means no
    /// `python` tool this session.
    pub kernel_unavailable: Option<crate::kernel::KernelUnavailable>,
    /// [`SessionConfig::host`].
    pub host: SessionHost,
    pub harness: HarnessCell,
    pub host_requests: HostRequestRegistry,
    services: Mutex<Vec<ServiceStart>>,
    /// The provider runtime (failover, quota park, image routing, request
    /// timing), set when the session's own model collection is wrapped at
    /// open; `None` for sessions that share a collection (faux scripts).
    pub provider_runtime: OnceLock<Arc<super::models::provider::ProviderRuntime>>,
    /// The session's semantic-edge recorder (the ACP request-id ledger):
    /// mints the id every model request carries on the wire, and anchors
    /// child spawns and returns. Always built by `open_session` (a memory
    /// storage keeps it in memory-only mode).
    pub semantic_edges: Arc<super::observe::semantic_edges::SemanticEdgeRecorder>,
    /// The `eukhe.rlm` kernel pool, set when the extension installs (the
    /// daemon's out-of-band kernel lanes, [`super::rlm::kernel_bash_activity`]).
    pub(crate) rlm_kernels: OnceLock<Weak<super::rlm::KernelPool>>,
    /// The session's chat memory, set when the `eukhe.optchat` extension
    /// installs with a memory: a side request shapes its messages as the
    /// chat memory's `before_request` hook shapes a turn's.
    pub(crate) optchat: OnceLock<Weak<super::optchat::OptChat>>,
    /// Resolves once the `eukhe.compaction` observer serviced every commit
    /// published before the call; set when the observer starts.
    pub(crate) compaction_barrier: OnceLock<ObserverBarrier>,
    /// Resolves once the run service ([`super::ran_effects`]) read every
    /// commit published before the call; set when the service starts.
    pub(crate) runs_barrier: OnceLock<ObserverBarrier>,
    /// The jobs of the session.
    pub jobs: super::jobs::JobTable,
    /// The session's live state tree, set when the session opens.
    pub(crate) state_tree: OnceLock<Weak<super::LiveStateTree>>,
    /// The closing gate of the session's background parent submissions.
    pub(crate) closing: SessionClosing,
    /// The session's dynamic tools, reached through `dyn`: a host tool that comes after the roster was fixed joins here.
    pub tool_surface: super::tool_surface::ToolSurface,
    /// The auxiliary-model fallbacks this session has shown
    /// (`auxiliaryModel`; each cause shows once per session).
    pub auxiliary_notices: super::compaction::auxiliary_model::AuxiliaryNotices,
    /// The pause of this session's run (a worker tree's `pause_workers` /
    /// `resume_workers` with `ownRun`).
    pub run_pause: Arc<super::children::RunPause>,
    /// The session's budget: every provider request and tool call of the
    /// session passes it (a pass-through while the session has no budget).
    pub budget: Arc<BudgetGate>,
    /// The session's check feed: each report of its children's hand-back
    /// checks (start, each interval while one runs, end), for the
    /// frontends' status ([`super::EukheSession::checks`]).
    pub checks: tokio::sync::broadcast::Sender<eukhe_types::daemon::agent_tree::CheckProgress>,
    /// The workspace snapshots of `/undo` and `/diff`: a top-level session
    /// with durable storage keeps them; `None` for any other.
    pub turn_snapshots: Option<Arc<crate::undo::TurnSnapshots>>,
    /// [`SessionConfig::desktop`].
    pub(crate) desktop: super::computer::DesktopPort,
}

/// A barrier through a commit observer's queue.
pub(crate) type ObserverBarrier =
    Arc<dyn Fn() -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

/// The reports a check feed's slowest receiver may lag behind before it
/// misses the oldest.
const CHECK_FEED_CAPACITY: usize = 64;

/// The services `open_session` resolves before building [`HostDeps`].
pub(crate) struct ResolvedServices {
    pub storage_dir: Option<PathBuf>,
    pub settings: Arc<EukheSettings>,
    pub models: Models,
    pub resources: Arc<LoadedResources>,
    pub generic_mcp_servers: Vec<String>,
    pub mcp: Arc<Mutex<crate::mcp::McpManager>>,
    pub python_skills: Vec<KernelPythonSkill>,
    pub semantic_edges: Arc<super::observe::semantic_edges::SemanticEdgeRecorder>,
    pub kernel_unavailable: Option<crate::kernel::KernelUnavailable>,
    pub budget: Arc<BudgetGate>,
}

impl HostDeps {
    pub(crate) fn new(config: &SessionConfig, services: ResolvedServices) -> Self {
        let harness = HarnessCell::default();
        let turn_snapshots = (config.role.is_root() && services.storage_dir.is_some())
            .then(|| {
                crate::undo::TurnSnapshots::open(&config.agent_dir, &config.session_id, &config.cwd)
            })
            .flatten()
            .map(Arc::new);
        Self {
            run_pause: Arc::new(super::children::RunPause::new(harness.clone())),
            agent_dir: config.agent_dir.clone(),
            cwd: config.cwd.clone(),
            session_id: config.session_id.clone(),
            claims: Arc::new(super::claims::Claims::new(
                &config.agent_dir,
                &config.session_id,
            )),
            storage_dir: services.storage_dir,
            role: config.role.clone(),
            shape: SessionShape::of(&config.role, &services.settings.manager()),
            settings: services.settings,
            summary_delta: config.summary_delta.clone(),
            models: services.models,
            memory: config.memory.clone(),
            children: config.children.clone(),
            prompt: config.prompt.clone(),
            resources: services.resources,
            generic_mcp_servers: services.generic_mcp_servers,
            mcp: services.mcp,
            python_skills: services.python_skills,
            cron: config.cron.clone(),
            extra_host_handlers: config.extra_host_handlers.clone(),
            late_agent_message: config.late_agent_message.clone(),
            progress_note: config.progress_note.clone(),
            job_settled: config.job_settled.clone(),
            editor_permission: config.editor_permission.clone(),
            ran_effect_relay: config.ran_effect_relay.clone(),
            run_report: config.run_report.clone(),
            prewarm_kernel: config.prewarm_kernel,
            host: config.host,
            kernel_python: config.kernel_python.clone(),
            desktop: config.desktop.clone(),
            kernel_unavailable: services.kernel_unavailable,
            harness: harness.clone(),
            host_requests: HostRequestRegistry::default(),
            services: Mutex::new(Vec::new()),
            provider_runtime: std::sync::OnceLock::new(),
            rlm_kernels: OnceLock::new(),
            optchat: OnceLock::new(),
            compaction_barrier: OnceLock::new(),
            runs_barrier: OnceLock::new(),
            closing: SessionClosing::default(),
            jobs: super::jobs::JobTable::new(harness),
            state_tree: OnceLock::new(),
            tool_surface: super::tool_surface::ToolSurface::default(),
            auxiliary_notices: super::compaction::auxiliary_model::AuxiliaryNotices::default(),
            semantic_edges: services.semantic_edges,
            budget: services.budget,
            checks: tokio::sync::broadcast::Sender::new(CHECK_FEED_CAPACITY),
            turn_snapshots,
        }
    }

    /// Start `start` when the session opens (extensions call this at
    /// construction).
    pub fn add_service(&self, start: ServiceStart) {
        self.services
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(start);
    }

    /// The runtime's one blocking budget for a tool call
    /// (`toolBlockingBudgetMs`, read per call): past it a call settles
    /// `detached` and its work becomes a job (ADR 0010).
    #[must_use]
    pub fn blocking_budget(&self) -> std::time::Duration {
        self.settings.manager().get_tool_blocking_budget()
    }

    /// Wait until the session's commit observers serviced every commit
    /// published so far (their disclosure rows, e.g. a run's reported
    /// overflow outcome, are committed). Immediate before they start.
    pub async fn observers_settled(&self) {
        if let Some(barrier) = self.compaction_barrier.get() {
            barrier().await;
        }
    }

    /// Wait until the run service (a root's, [`super::ran_effects`]) read
    /// every commit published so far: each run that ended by then handed
    /// its report to [`SessionConfig::run_report`]. Immediate before it
    /// starts and in a subagent.
    pub async fn runs_settled(&self) {
        if let Some(barrier) = self.runs_barrier.get() {
            barrier().await;
        }
    }

    /// The kernel-unavailable notification of this session, for a client
    /// that shows notifications
    /// ([`super::rlm::kernel_unavailable_notice`]): why the kernel cannot
    /// start and the fix, in a top-level session (a child has no client
    /// of its own to tell). `None` while the kernel is usable.
    #[must_use]
    pub fn kernel_unavailable_notice(&self) -> Option<String> {
        if !self.role.is_root() {
            return None;
        }
        self.kernel_unavailable
            .as_ref()
            .map(super::rlm::kernel_unavailable_notice::notice_text)
    }

    /// Begin closing: from here on the session's background work submits
    /// no new parent input (a child's report stays owed to the reopened
    /// session). The worker calls it before the abort that precedes its
    /// close; [`super::EukheSession::close`] calls it too. Idempotent.
    pub async fn begin_close(&self) {
        self.closing.begin().await;
    }

    pub(crate) fn take_services(&self) -> Vec<ServiceStart> {
        std::mem::take(&mut *self.services.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

//! The child-session host seam: the supervisor operations an
//! `eukhe.rlm.child` task drives, narrowed to primitives.
//!
//! The host is a set of idempotent primitives rather than an in-memory
//! owner of the child lifecycle (spawn, settle watching, the terminal
//! notice, the roster): the lifecycle lives in the parent's durable
//! task, so it survives a parent restart. Every mutating call carries an
//! explicit idempotency key; a rerun after a crash repeats the call with the
//! same key and must observe the first call's effect, never a second one.

use super::work_list::ItemAccount;
use crate::child_workspace::{CheckRun, ScopedHandback, WorkspaceMode};
use crate::durable::acceptance::describe;
use eukhe_bend::rules::agent_tree::Patch;
use eukhe_types::acceptance::{AcceptanceLabel, AcceptanceSeed, AcceptanceState, CheckVerdict};
use eukhe_types::daemon::agent_tree::CheckProgress;
use eukhe_types::daemon::agent_tree::TreePlace;
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::{ImageContent, Usage};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

/// One pending host call. Boxed because the host crosses the
/// eukhe-core/eukhe-daemon boundary as a dyn object.
pub type RlmHostFuture<'a, T> = BoxFuture<'a, anyhow::Result<T>>;

/// The identity of one child session, derived from the parent session id
/// and the child task id, so a rerun of the spawn names the same child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildIdentity {
    /// Roster id (`sub-<8 hex>`), the kernel-visible child handle.
    pub rlm_child_id: String,
    /// Durable session id (UUID) of the child session.
    pub session_id: String,
}

/// Create one recursive child session (no prompt yet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildSpawnRequest {
    /// `rlm:<taskId>:spawn`.
    pub idempotency_key: String,
    pub child: RlmChildIdentity,
    /// The resolved session name (explicit or the default slug).
    pub name: String,
    /// The task prompt, mirrored into the child's runtime metadata.
    pub prompt: String,
    /// Model reference (selector or short form); `None` inherits the
    /// parent's. The host resolves it against its allowlist.
    pub model: Option<String>,
    /// Validated thinking level; the host checks model support. `None`
    /// inherits the parent's.
    pub thinking: Option<String>,
    /// The child's recursion depth (parent depth + 1).
    pub depth: u32,
    /// The depth bound the child inherits.
    pub max_depth: u32,
    /// The parent's in-flight request the spawn anchors to (TS
    /// `spawnedByRequestId`).
    pub spawned_by_request_id: Option<String>,
    /// The parent's durable task that owns the child (`eukhe.rlm.child`).
    pub parent_task_id: String,
    /// Where the child works: the parent's directory or its own
    /// copy-on-write copy of the parent's workspace.
    pub workspace: WorkspaceMode,
    /// The child is a worker of a main session (`sessionShape`
    /// `main-worker`): it keeps a chat of its own (as a top-level session
    /// does; it never reads main's) and gets the worker doctrine, and an
    /// unpinned model falls back to `workerModel`, then the parent's model
    /// (never `subagentDefaultModel`).
    pub worker: bool,
    /// The checks the child's task starts with (`rlm.spawn`'s `accept`):
    /// the parent is their owner, so the child's worker cannot change
    /// them. The host puts them in the child's create config, which sets
    /// them before the child's first run. `None`: the child has no checks.
    pub acceptance: Option<AcceptanceSeed>,
    /// The child's place in the agent tree: the host sets it as the child
    /// session's `treeRole`, `treeScope`, `treePath`, `treeAllowance` and
    /// `treeDeadline` runtime metadata, from which the child reads it.
    pub tree: Option<TreePlace>,
}

/// The created (or, on a repeated key, the previously created) child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildSession {
    /// The supervisor routing id of the child session.
    pub active_session_id: String,
    /// The persisted session id; equals the requested identity's.
    pub session_id: String,
    /// The session name the supervisor admitted.
    pub session_name: String,
    /// Directory holding the child's durable session.
    pub session_dir: String,
    /// The resolved `provider/id` model selector.
    pub model: String,
}

/// Prompt a created child, once per key. The host admits the message as
/// the parent's `agent_message` row (TS `spawnMessage`): its content is
/// [`ChildMessageKind::label`], a blank line and `prompt`, then `images`;
/// its details carry `id` = `row_id`, `message` = `prompt`,
/// `deliveryKind`, and `details`.
#[derive(Debug, Clone, PartialEq)]
pub struct RlmChildPromptRequest {
    /// `rlm:<taskId>:prompt` (a forward: `rlm:forward:<call>`).
    pub idempotency_key: String,
    pub session_id: String,
    /// The child's roster id.
    pub rlm_child_id: String,
    pub prompt: String,
    /// What the message is to the child: its label and its lane.
    pub kind: ChildMessageKind,
    /// The row's `details.id`: `spawn:<rlm_child_id>` for a spawn's
    /// kickoff, `task:<taskId>` for a re-task, `forward:<call>` for a
    /// forward.
    pub row_id: String,
    /// More row details (`userMessages`, `note`), merged in.
    pub details: Option<serde_json::Map<String, serde_json::Value>>,
    /// The images of the user's messages a hand-over carries, in their
    /// order (none for a plain task).
    pub images: Vec<ImageContent>,
}

impl RlmChildPromptRequest {
    /// A spawn's task prompt: kind [`ChildMessageKind::Task`], row id
    /// `spawn:<rlm_child_id>`, no further details.
    #[must_use]
    pub fn task(
        idempotency_key: String,
        session_id: String,
        rlm_child_id: String,
        prompt: String,
    ) -> Self {
        Self {
            row_id: format!("spawn:{rlm_child_id}"),
            idempotency_key,
            session_id,
            rlm_child_id,
            prompt,
            kind: ChildMessageKind::Task,
            details: None,
            images: Vec::new(),
        }
    }
}

/// What a parent's message is to the child (`details.deliveryKind`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChildMessageKind {
    /// A task: the child works on it and its watch reports the end. Queued
    /// behind a running turn (follow-up lane).
    #[default]
    Task,
    /// The user's words for the running work: placed at the child's next
    /// boundary (steer lane); not an order to change course.
    Context,
    /// The user's change of course: placed at the child's next boundary
    /// (steer lane); the child re-plans.
    Redirect,
}

impl ChildMessageKind {
    /// The label the message's content starts with (the child's doctrine
    /// names each).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Task => "[task from parent]",
            Self::Context => "[context from user via main]",
            Self::Redirect => "[redirect from user via main]",
        }
    }

    /// The wire name (`details.deliveryKind`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Context => "context",
            Self::Redirect => "redirect",
        }
    }

    /// Whether the message joins a running turn at its next boundary
    /// (steer) instead of waiting for the turn to end.
    #[must_use]
    pub fn steers(self) -> bool {
        match self {
            Self::Task => false,
            Self::Context | Self::Redirect => true,
        }
    }
}

/// Take an isolated child's workspace changes back into the parent's, by
/// the child's scope: `scope` masks `units` (paths relative to the
/// workspace root); a write outside it is returned, never applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildHandbackRequest {
    pub session_id: String,
    pub rlm_child_id: String,
    pub units: Vec<String>,
    pub scope: Vec<bool>,
}

/// The checks of a handed-back writer, after its integration.
#[derive(Debug, Clone)]
pub struct RlmChildCheckRequest {
    pub handback: RlmChildHandbackRequest,
    /// Hears each check's reports: its start, each interval while it runs,
    /// its end.
    pub progress: tokio::sync::broadcast::Sender<CheckProgress>,
}

/// A writer's two checks: the project's check in the child's checkout,
/// then in the parent's workspace after integration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandbackChecks {
    /// The check in the child's checkout over what it changed.
    pub child_check: CheckRun,
    /// The check in the parent's workspace over what was taken.
    pub parent_check: CheckRun,
}

/// A writer's hand-back with its checks; both checks are
/// [`CheckRun::Pending`] from the integration until they ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RlmChildHandback {
    pub handback: ScopedHandback,
    /// The check in the child's checkout over what it changed.
    pub child_check: CheckRun,
    /// The check in the parent's workspace over what was taken.
    pub parent_check: CheckRun,
}

impl RlmChildHandback {
    /// The hand-back and both checks as the parent reads them.
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{}\nIn the child's checkout: {}\nAfter integration: {}",
            self.handback.text(),
            self.child_check.text(),
            self.parent_check.text()
        )
    }
}

/// Long-poll one child until its run settles or the budget ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildWaitRequest {
    pub session_id: String,
    /// The child's roster id: a settled run completes the child's display
    /// entry (`rlm-subagent.json`) in its per-child directory.
    pub rlm_child_id: String,
    /// The long-poll budget; returning earlier with `Running` is allowed.
    pub timeout_ms: u64,
}

/// What one wait observed.
#[derive(Debug, Clone, PartialEq)]
pub struct RlmChildObservation {
    pub state: RlmChildRunState,
    /// The child's cumulative billable usage (its own spend plus its
    /// descendants'); `None` when the host has nothing to report yet.
    pub usage: Option<Usage>,
    /// The child's progress token ([`RlmChildOutcome::progress`]); `None`
    /// when the observation did not read the child's outcome.
    pub progress: Option<u64>,
    /// The full text of the child's final answer, once it answered
    /// ([`RlmChildOutcome::answer`]).
    pub answer: Option<String>,
    /// The child's run is paused ([`RlmChildOutcome::paused`]): the watch
    /// does not count this wait toward its stall clock.
    pub paused: bool,
    /// The verdict of the child's acceptance on its final state, once its
    /// run settled ([`RlmChildOutcome::acceptance`]).
    pub acceptance: Option<RlmChildVerdict>,
    /// The child's account of its work list, once its run settled
    /// ([`RlmChildOutcome::items`]).
    pub items: Option<ItemAccount>,
}

/// A child's `get_run_outcome` reply: its run state and its progress
/// token. The token changes when the child or one of its unsettled
/// descendants does new work (a tool call with a result it did not have
/// before, or an accepted progress note: [`super::WorkLedger`]; or output
/// a job of its kernel wrote). Events alone (streamed deltas, retries,
/// answers, a repeat of the same calls with the same results) do not
/// change it: the parent's watch reports a child whose token stays the
/// same for `subagentStallMs` as stalled. A worker started by an older
/// binary sends no token (`None`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RlmChildOutcome {
    #[serde(flatten)]
    pub state: RlmChildRunState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u64>,
    /// The full text of the child's last assistant answer, capped at
    /// [`RLM_CHILD_ANSWER_MAX_BYTES`]; `None` while it runs, after a
    /// failure, and from a worker of an older binary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// The child's run is paused (`pause_workers` with `ownRun`): nothing
    /// new starts until a resume or a waking message, so no progress is
    /// due; `false` from a worker of an older binary.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// The verdict of the child's acceptance on its final state, read by
    /// the child's harness from its acceptance (never from the child's
    /// words); set once its run settled (answered or failed) and only
    /// when its task carries checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<RlmChildVerdict>,
    /// The child's account of its work list (`rlm.items`), read from its
    /// own document once its run settled; `None` when it gave none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<ItemAccount>,
}

/// What a child's acceptance says about its final state: the label, how
/// many of its checks were confirmed on that state, and how each other
/// check ended. The child's harness reads it from the child's acceptance;
/// the child's own words never make it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RlmChildVerdict {
    /// The label of the child's result on its final state.
    pub label: AcceptanceLabel,
    /// The checks confirmed on that state.
    pub confirmed: usize,
    /// The checks the child's task carries.
    pub checks: usize,
    /// One line per check not confirmed on that state: what it asks and
    /// how it ended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<String>,
}

impl RlmChildVerdict {
    /// The verdict of `state`; `None` when the task has no checks.
    #[must_use]
    pub fn of(state: &AcceptanceState) -> Option<Self> {
        if state.checks.is_empty() {
            return None;
        }
        let mut confirmed = 0;
        let mut open = Vec::new();
        for check in &state.checks {
            let what = describe(&check.spec);
            match &check.result {
                Some(result) if result.at != state.state => open.push(format!(
                    "{what}: stale ({} on an earlier state)",
                    result.verdict.as_str()
                )),
                Some(result) if result.verdict == CheckVerdict::Confirmed => confirmed += 1,
                Some(result) => open.push(format!(
                    "{what}: {}: {}",
                    result.verdict.as_str(),
                    result.summary
                )),
                None => open.push(format!("{what}: not judged")),
            }
        }
        Some(Self {
            label: state.label,
            confirmed,
            checks: state.checks.len(),
            open,
        })
    }

    /// The verdict of a child that got `checks` checks and has not ended:
    /// unverified, nothing confirmed yet.
    #[must_use]
    pub fn pending(checks: usize) -> Self {
        Self {
            label: AcceptanceLabel::Unverified,
            confirmed: 0,
            checks,
            open: Vec::new(),
        }
    }

    /// `<label> (<k>/<n> checks confirmed on its final state)`.
    #[must_use]
    pub fn headline(&self) -> String {
        format!(
            "{} ({}/{} checks confirmed on its final state)",
            self.label.text(),
            self.confirmed,
            self.checks
        )
    }

    /// The headline, then the checks not confirmed, on one line.
    #[must_use]
    pub fn summary(&self) -> String {
        if self.open.is_empty() {
            return self.headline();
        }
        format!(
            "{}; not confirmed: {}",
            self.headline(),
            self.open.join("; ")
        )
    }

    /// The verdict as a report to the parent: the headline, then one line
    /// per check not confirmed.
    #[must_use]
    pub fn text(&self) -> String {
        let mut lines = vec![format!(
            "Acceptance, checked by the harness on the child's final state: {}",
            self.headline()
        )];
        lines.extend(self.open.iter().map(|line| format!("- {line}")));
        lines.join("\n")
    }
}

/// The largest final answer a child's outcome carries, in bytes.
pub const RLM_CHILD_ANSWER_MAX_BYTES: usize = 256 * 1024;

/// Run state of a child's task, read from the child's own durable state:
/// its run in flight, the terminal of its last run, and the background
/// jobs it still owns. A child worker answers this as its
/// `get_run_outcome`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RlmChildRunState {
    /// The child (or one of its descendants) still has work in flight.
    Running,
    /// The child's run ended, but background jobs it started (kernel jobs,
    /// its own children) still run; their settlement wakes it, so the
    /// child is not done.
    Idle { pending_jobs: u32 },
    /// The child's last run ended with an answer and nothing is pending.
    /// Whether the child replied to this parent meanwhile is the child
    /// row's own durable mark ([`super::mark_child_replied`]).
    Answered {
        /// The child's final assistant text, compacted for the roster.
        answer_preview: Option<String>,
    },
    /// The child's run failed.
    Failed {
        failure: ChildFailure,
        error: String,
    },
}

/// Abort a child's in-flight run, or stop the child's agent, once per key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildCancelRequest {
    /// `rlm:<taskId>:cancel` or `rlm:<taskId>:stop`.
    pub idempotency_key: String,
    pub session_id: String,
}

/// Pause or resume a child's tree: its own run and every descendant's
/// (`pause_workers` / `resume_workers` with `ownRun`). A pause cancels
/// nothing: running calls finish, nothing new starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildPauseRequest {
    pub session_id: String,
    pub action: PauseAction,
}

/// Which way a [`RlmChildPauseRequest`] goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseAction {
    Pause,
    Resume,
}

/// Run one typed session command (`/auto ...`, `/autonomous ...`) on a
/// child, as if typed there: main's directors apply to its worker. A
/// stopped child wakes for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildCommandRequest {
    pub session_id: String,
    /// The command as the user typed it.
    pub text: String,
}

/// Tear a child session down with its ledger tombstone, once per key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildDeleteRequest {
    /// `rlm:<taskId>:delete`.
    pub idempotency_key: String,
    pub session_id: String,
    pub rlm_child_id: String,
}

/// Live facts about one child the host can see (overlaid on the durable
/// roster by `rlm.list_subagents`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildListing {
    pub session_id: String,
    /// `waiting` | `writing` | `executing`; `None` when unknown.
    pub activity: Option<RlmChildActivityKind>,
    pub tool_name: Option<String>,
    pub tool_use_count: Option<u64>,
    /// The child's latest accepted `rlm.progress.note`.
    pub progress_note: Option<String>,
    pub last_activity_at: Option<u64>,
    /// The child's tree is paused (its summary's `isPaused`).
    pub paused: bool,
}

/// What a running child is doing (`RlmSubagentActivity.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RlmChildActivityKind {
    Waiting,
    Writing,
    Executing,
}

impl RlmChildActivityKind {
    /// The wire string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Writing => "writing",
            Self::Executing => "executing",
        }
    }
}

/// What one `rlm.rename` renames (TS `renameAgentFamilySession`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RlmRenameTarget {
    /// The calling session. `selector` is an explicit `session_id` the
    /// parent registry could not resolve: the host renames itself only when
    /// it names this session's routing id, else refuses. `None` when the
    /// caller omitted it or named the durable session id.
    Session { selector: Option<String> },
    /// One direct child, by its durable session id.
    Child { session_id: String },
}

/// Rename the calling session or one direct child (`rlm.rename`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmRenameRequest {
    /// The normalized name (spawn-name rules already applied).
    pub name: String,
    pub target: RlmRenameTarget,
}

/// The supervisor child-session machinery the daemon supplies to a parent
/// session.
///
/// Implementations must make every keyed call idempotent: a repeated key
/// returns the first call's outcome (or an equivalent no-op success) and
/// never creates, prompts, cancels, or deletes twice. `spawn` must create the
/// child under the requested [`RlmChildIdentity`] so a parent restart finds
/// the same session. `wait_settled` is a long poll: it returns `Running`
/// when its budget ends, `Settled` only after a stability re-check (a prompt
/// admitted to an idle worker can read idle once before its turn starts),
/// and `Err` when the child cannot be reached right now (the watch counts
/// these; a child whose worker is gone settles `Failed`). Sessions without a
/// host use [`NoRlmChildren`].
pub trait RlmSubagentHost: Send + Sync {
    /// Create one recursive child session (no prompt).
    fn spawn(&self, request: RlmChildSpawnRequest) -> RlmHostFuture<'_, RlmChildSession>;
    /// Admit the task prompt into a created child.
    fn prompt(&self, request: RlmChildPromptRequest) -> RlmHostFuture<'_, ()>;
    /// Long-poll a child for its run to settle.
    fn wait_settled(&self, request: RlmChildWaitRequest) -> RlmHostFuture<'_, RlmChildObservation>;
    /// Abort a child's in-flight run.
    fn cancel(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()>;
    /// Stop a child's agent (the `rlm` kill path): its worker ends and the
    /// session stays (a later prompt wakes it). A child no worker hosts is
    /// already stopped.
    fn stop(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()>;
    /// Delete a child session.
    fn delete(&self, request: RlmChildDeleteRequest) -> RlmHostFuture<'_, ()>;
    /// Live facts about this parent's children: one listing per child the
    /// host spawned in this process. `rlm.list_subagents` addresses a
    /// spawned child without a listing (spawned by an earlier process of
    /// the session) by its durable session id instead of its recorded
    /// routing id.
    fn list(&self) -> RlmHostFuture<'_, Vec<RlmChildListing>>;
    /// Rename this session or one direct child. The host owns name
    /// reservation across the agent family; a parent-directed rename marks
    /// the child's transcript notice with the parent.
    fn rename(&self, request: RlmRenameRequest) -> RlmHostFuture<'_, ()>;
    /// Stop an isolated child (its session stays), then take the writes
    /// of its workspace inside its scope back into the parent's workspace
    /// at once, before any check (idempotent: a repeat returns the first
    /// hand-back's record and stops nothing). `None`: the child works in
    /// the shared workspace.
    fn hand_back(
        &self,
        request: RlmChildHandbackRequest,
    ) -> RlmHostFuture<'_, Option<ScopedHandback>>;
    /// The checks of a handed-back child: the project's check in its
    /// checkout over what it changed (`CheckRun::None` once the checkout
    /// is gone), then in the parent's workspace over what was taken; each
    /// reports on `request.progress` while it runs. Ends the checkout
    /// after them. `None`: the child works in the shared workspace.
    fn check(&self, request: RlmChildCheckRequest) -> RlmHostFuture<'_, Option<HandbackChecks>>;
    /// End a handed-back child's checkout without its checks (an abort
    /// cut them): its copies go, as after [`Self::check`]. Idempotent; a
    /// child without a checkout closes nothing.
    fn close(&self, request: RlmChildHandbackRequest) -> RlmHostFuture<'_, ()>;
    /// The patch of an isolated child's workspace over `units` (what it
    /// changed since its start), taking nothing back: a failed child's
    /// partial work stays in its workspace. `None`: the child works in the
    /// shared workspace.
    fn measure(&self, request: RlmChildHandbackRequest) -> RlmHostFuture<'_, Option<Patch>>;
    /// Pause or resume a child's tree (idempotent: pausing a paused tree
    /// or resuming a running one changes nothing).
    fn pause(&self, request: RlmChildPauseRequest) -> RlmHostFuture<'_, ()>;
    /// Run a typed session command on a child; its failure is the
    /// command's (the child already recorded it).
    fn session_command(&self, request: RlmChildCommandRequest) -> RlmHostFuture<'_, ()>;
}

/// Host behavior for sessions with no child runtime: spawns fail
/// explicitly, the roster overlay is empty. Child primitives fail because no
/// child can exist without a spawn.
pub struct NoRlmChildren;

const NO_CHILD_RUNTIME: &str = "this session has no RLM child runtime";

impl RlmSubagentHost for NoRlmChildren {
    fn spawn(&self, _request: RlmChildSpawnRequest) -> RlmHostFuture<'_, RlmChildSession> {
        Box::pin(async {
            anyhow::bail!(
                "rlm.spawn requires a daemon-backed session: this session has no RLM child runtime"
            );
        })
    }

    fn prompt(&self, _request: RlmChildPromptRequest) -> RlmHostFuture<'_, ()> {
        Box::pin(async { anyhow::bail!("{NO_CHILD_RUNTIME}") })
    }

    fn wait_settled(
        &self,
        _request: RlmChildWaitRequest,
    ) -> RlmHostFuture<'_, RlmChildObservation> {
        Box::pin(async { anyhow::bail!("{NO_CHILD_RUNTIME}") })
    }

    fn cancel(&self, _request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()> {
        Box::pin(async { anyhow::bail!("{NO_CHILD_RUNTIME}") })
    }

    fn stop(&self, _request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()> {
        Box::pin(async { anyhow::bail!("{NO_CHILD_RUNTIME}") })
    }

    fn delete(&self, _request: RlmChildDeleteRequest) -> RlmHostFuture<'_, ()> {
        Box::pin(async { anyhow::bail!("{NO_CHILD_RUNTIME}") })
    }

    fn list(&self) -> RlmHostFuture<'_, Vec<RlmChildListing>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn pause(&self, _request: RlmChildPauseRequest) -> RlmHostFuture<'_, ()> {
        Box::pin(async { anyhow::bail!("{NO_CHILD_RUNTIME}") })
    }

    fn session_command(&self, _request: RlmChildCommandRequest) -> RlmHostFuture<'_, ()> {
        Box::pin(async { anyhow::bail!("{NO_CHILD_RUNTIME}") })
    }

    fn rename(&self, _request: RlmRenameRequest) -> RlmHostFuture<'_, ()> {
        Box::pin(async {
            anyhow::bail!(
                "rlm.rename requires a daemon-backed session: this session has no RLM child runtime"
            )
        })
    }

    fn hand_back(
        &self,
        _request: RlmChildHandbackRequest,
    ) -> RlmHostFuture<'_, Option<ScopedHandback>> {
        Box::pin(async { Ok(None) })
    }

    fn check(&self, _request: RlmChildCheckRequest) -> RlmHostFuture<'_, Option<HandbackChecks>> {
        Box::pin(async { Ok(None) })
    }

    fn close(&self, _request: RlmChildHandbackRequest) -> RlmHostFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn measure(&self, _request: RlmChildHandbackRequest) -> RlmHostFuture<'_, Option<Patch>> {
        Box::pin(async { Ok(None) })
    }
}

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

pub type RlmHostFuture<'a, T> = BoxFuture<'a, anyhow::Result<T>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildIdentity {
  pub rlm_child_id: String,
  pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildSpawnRequest {
  pub idempotency_key: String,
  pub child: RlmChildIdentity,
  pub name: String,
  pub prompt: String,
  pub model: Option<String>,
  pub thinking: Option<String>,
  pub depth: u32,
  pub max_depth: u32,
  pub spawned_by_request_id: Option<String>,
  pub parent_task_id: String,
  pub workspace: WorkspaceMode,
  pub worker: bool,
  pub acceptance: Option<AcceptanceSeed>,
  pub tree: Option<TreePlace>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildSession {
  pub active_session_id: String,
  pub session_id: String,
  pub session_name: String,
  pub session_dir: String,
  pub model: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RlmChildPromptRequest {
  pub idempotency_key: String,
  pub session_id: String,
  pub rlm_child_id: String,
  pub prompt: String,
  pub kind: ChildMessageKind,
  pub row_id: String,
  pub details: Option<serde_json::Map<String, serde_json::Value>>,
  pub images: Vec<ImageContent>,
}

impl RlmChildPromptRequest {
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChildMessageKind {
  #[default]
  Task,
  Context,
  Redirect,
}

/// Each message kind's label, wire name and whether it steers a running
/// turn, in enum order.
const MESSAGE_KIND_FACTS: [(ChildMessageKind, &str, &str, bool); 3] = [
  (ChildMessageKind::Task, "[task from parent]", "task", false),
  (
    ChildMessageKind::Context,
    "[context from user via main]",
    "context",
    true,
  ),
  (
    ChildMessageKind::Redirect,
    "[redirect from user via main]",
    "redirect",
    true,
  ),
];

impl ChildMessageKind {
  fn facts(self) -> &'static (ChildMessageKind, &'static str, &'static str, bool) {
    &MESSAGE_KIND_FACTS[self as usize]
  }

  /// The label the message's content starts with (the child's doctrine
  /// names each).
  #[must_use]
  pub fn label(self) -> &'static str {
    self.facts().1
  }

  #[must_use]
  pub fn as_str(self) -> &'static str {
    self.facts().2
  }

  #[must_use]
  pub fn steers(self) -> bool {
    self.facts().3
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildHandbackRequest {
  pub session_id: String,
  pub rlm_child_id: String,
  pub units: Vec<String>,
  pub scope: Vec<bool>,
}

#[derive(Debug, Clone)]
pub struct RlmChildCheckRequest {
  pub handback: RlmChildHandbackRequest,
  pub progress: tokio::sync::broadcast::Sender<CheckProgress>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandbackChecks {
  pub child_check: CheckRun,
  pub parent_check: CheckRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RlmChildHandback {
  pub handback: ScopedHandback,
  pub child_check: CheckRun,
  pub parent_check: CheckRun,
}

impl RlmChildHandback {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildWaitRequest {
  pub session_id: String,
  pub rlm_child_id: String,
  pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RlmChildObservation {
  /// The child's run outcome, with the fields its state carries.
  pub state: RlmChildOutcome,
  /// The child's cumulative billable usage (its own spend plus its
  /// descendants'); `None` when the host has nothing to report yet.
  pub usage: Option<Usage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "state",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum RlmChildOutcome {
  /// The child (or one of its descendants) still has work in flight.
  Running {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    progress: Option<u64>,
    /// The child's run is paused (`pause_workers` with `ownRun`): nothing
    /// new starts until a resume or a waking message, so no progress is
    /// due; `false` from a worker of an older binary.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
  },
  /// The child's run ended, but background jobs it started (kernel jobs,
  /// its own children) still run; their settlement wakes it, so the
  /// child is not done.
  Idle {
    /// The background jobs still running.
    pending_jobs: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    progress: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
  },
  /// The child's last run ended with an answer and nothing is pending.
  /// Whether the child replied to this parent meanwhile is the child
  /// row's own durable mark ([`super::mark_child_replied`]).
  Answered {
    /// The child's final assistant text, compacted for the roster.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    progress: Option<u64>,
    /// The full text of the child's last assistant answer, capped at
    /// [`RLM_CHILD_ANSWER_MAX_BYTES`]; `None` from a worker of an older
    /// binary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    /// The verdict of the child's acceptance on its final state, read
    /// by the child's harness from its acceptance (never from the
    /// child's words), only when its task carries checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
    /// The child's account of its work list (`rlm.items`), read from
    /// its own document; `None` when it gave none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    items: Option<ItemAccount>,
  },
  /// The child's run failed.
  Failed {
    failure: ChildFailure,
    error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    progress: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    items: Option<ItemAccount>,
  },
}

impl RlmChildOutcome {
  /// The state name, without its per-state fields.
  #[must_use]
  pub fn run_state(&self) -> RlmChildRunState {
    match self {
      Self::Running { .. } => RlmChildRunState::Running,
      Self::Idle { pending_jobs, .. } => RlmChildRunState::Idle {
        pending_jobs: *pending_jobs,
      },
      Self::Answered { answer_preview, .. } => RlmChildRunState::Answered {
        answer_preview: answer_preview.clone(),
      },
      Self::Failed { failure, error, .. } => RlmChildRunState::Failed {
        failure: *failure,
        error: error.clone(),
      },
    }
  }

  /// Whether the child's tree is paused.
  #[must_use]
  pub fn paused(&self) -> bool {
    match self {
      Self::Running { paused, .. }
      | Self::Idle { paused, .. }
      | Self::Answered { paused, .. }
      | Self::Failed { paused, .. } => *paused,
    }
  }

  /// Attach the settled fields to a terminal outcome, consuming the old
  /// value; a running or idle outcome is unchanged.
  #[must_use]
  pub fn settle(self, acceptance: Option<RlmChildVerdict>, items: Option<ItemAccount>) -> Self {
    match self {
      Self::Answered {
        answer_preview,
        progress,
        answer,
        paused,
        ..
      } => Self::Answered {
        answer_preview,
        progress,
        answer,
        paused,
        acceptance,
        items,
      },
      Self::Failed {
        failure,
        error,
        progress,
        paused,
        ..
      } => Self::Failed {
        failure,
        error,
        progress,
        paused,
        acceptance,
        items,
      },
      running @ (Self::Running { .. } | Self::Idle { .. }) => running,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RlmChildVerdict {
  pub label: AcceptanceLabel,
  pub confirmed: usize,
  pub checks: usize,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub open: Vec<String>,
}

impl RlmChildVerdict {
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

  #[must_use]
  pub fn pending(checks: usize) -> Self {
    Self {
      label: AcceptanceLabel::Unverified,
      confirmed: 0,
      checks,
      open: Vec::new(),
    }
  }

  #[must_use]
  pub fn headline(&self) -> String {
    format!(
      "{} ({}/{} checks confirmed on its final state)",
      self.label.text(),
      self.confirmed,
      self.checks
    )
  }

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

pub const RLM_CHILD_ANSWER_MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "state",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum RlmChildRunState {
  Running,
  Idle {
    pending_jobs: u32,
  },
  Answered {
    answer_preview: Option<String>,
  },
  Failed {
    failure: ChildFailure,
    error: String,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildCancelRequest {
  pub idempotency_key: String,
  pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildPauseRequest {
  pub session_id: String,
  pub action: PauseAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseAction {
  Pause,
  Resume,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildCommandRequest {
  pub session_id: String,
  pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildDeleteRequest {
  pub idempotency_key: String,
  pub session_id: String,
  pub rlm_child_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildListing {
  pub session_id: String,
  pub activity: Option<RlmChildActivityKind>,
  pub tool_name: Option<String>,
  pub tool_use_count: Option<u64>,
  pub progress_note: Option<String>,
  pub last_activity_at: Option<u64>,
  pub paused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RlmChildActivityKind {
  Waiting,
  Writing,
  Executing,
}

const ACTIVITY_NAMES: [&str; 3] = ["waiting", "writing", "executing"];

impl RlmChildActivityKind {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    ACTIVITY_NAMES[self as usize]
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RlmRenameTarget {
  Session { selector: Option<String> },
  Child { session_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmRenameRequest {
  pub name: String,
  pub target: RlmRenameTarget,
}

pub trait RlmSubagentHost: Send + Sync {
  fn spawn(&self, request: RlmChildSpawnRequest) -> RlmHostFuture<'_, RlmChildSession>;
  fn prompt(&self, request: RlmChildPromptRequest) -> RlmHostFuture<'_, ()>;
  fn wait_settled(&self, request: RlmChildWaitRequest) -> RlmHostFuture<'_, RlmChildObservation>;
  fn cancel(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()>;
  fn stop(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()>;
  fn delete(&self, request: RlmChildDeleteRequest) -> RlmHostFuture<'_, ()>;
  fn list(&self) -> RlmHostFuture<'_, Vec<RlmChildListing>>;
  fn rename(&self, request: RlmRenameRequest) -> RlmHostFuture<'_, ()>;
  fn hand_back(
    &self,
    request: RlmChildHandbackRequest,
  ) -> RlmHostFuture<'_, Option<ScopedHandback>>;
  fn check(&self, request: RlmChildCheckRequest) -> RlmHostFuture<'_, Option<HandbackChecks>>;
  fn close(&self, request: RlmChildHandbackRequest) -> RlmHostFuture<'_, ()>;
  fn measure(&self, request: RlmChildHandbackRequest) -> RlmHostFuture<'_, Option<Patch>>;
  fn pause(&self, request: RlmChildPauseRequest) -> RlmHostFuture<'_, ()>;
  fn session_command(&self, request: RlmChildCommandRequest) -> RlmHostFuture<'_, ()>;
}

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

  fn wait_settled(&self, _request: RlmChildWaitRequest) -> RlmHostFuture<'_, RlmChildObservation> {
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

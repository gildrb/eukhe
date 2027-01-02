use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_bend::rules::agent_tree::Patch;
use eukhe_bend::wire::Writer;
use eukhe_bend::{decide, Entry};
use eukhe_chord::context::{AbortSignal, Context};
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_durable::harness::types::{InputSubmissionDraft, Submission, SubmissionAbort, WhenBusy};
use eukhe_durable::session::{SessionError, SessionResult, TaskDefinitionRef, Tx};
use eukhe_durable::tasks::{
  define_task, AnyTask, Migrated, NextTaskState, RunningTask, Task, TaskDefinition, TaskRuntime,
};
use eukhe_durable::types::{
  ConversationId, EntryId, SubmissionState, SubmissionStatus, TaskId, TaskOptions, TaskOutcome,
  TaskOutcomeError, TaskOwnership,
};
use eukhe_platform::kill_point::kill_point;
use eukhe_types::acceptance::AcceptanceSeed;
use eukhe_types::daemon::agent_tree::TreePlace;
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::{Usage, UserContent};
use serde::{Deserialize, Serialize};

use super::host::{
  ChildMessageKind, HandbackChecks, RlmChildCancelRequest, RlmChildCheckRequest, RlmChildHandback,
  RlmChildHandbackRequest, RlmChildIdentity, RlmChildObservation, RlmChildOutcome,
  RlmChildPromptRequest, RlmChildSpawnRequest, RlmChildVerdict, RlmChildWaitRequest,
  RlmSubagentHost,
};
use super::notice::{ChildReport, DELETED_BY_PARENT};
use super::registry::{
  child_identity, missing_row, read_children, tx_attribute_usage, tx_put_answer, tx_remove_row,
  tx_row, tx_update_row, ChildRow, ChildStatus, HandbackOutcome,
};
use super::requests::whole_ms;
use super::tree::{self, End, Local, Slot};
use super::watch::{get_clock, get_report, verdict, Call, Obs, Report, Vigil, CHILD_POLL_FAILURES};
use super::work_list::{task_text, HandBack};
use super::worker_queue;
use crate::budget::BudgetGate;
use crate::orchestration::child_workspace::{CheckRun, WorkspaceMode};
use crate::session::deps::{HarnessCell, SessionClosing};
use crate::session::observe::semantic_edges::{
  last_committed_request_id, SemanticEdgeRecorder, SEMANTIC_EDGES_LEDGER_FILENAME,
};
use crate::session::settings::EukheSettings;

pub(crate) const CHILD_TASK_KIND: &str = "eukhe.rlm.child";
pub(crate) const WATCH_WAIT_SLICE_MS: u64 = 60_000;
pub(crate) const WATCH_POLL_INTERVAL_MS: f64 = 2_000.0;
const CANCELLED_BY_USER: &str = "Cancelled by user";
const FIRST_REPORT_ORDINAL: u32 = 1;

pub(crate) struct ChildrenServices {
  pub(crate) host: Arc<dyn RlmSubagentHost>,
  pub(crate) parent_session_id: String,
  pub(crate) cwd: std::path::PathBuf,
  pub(crate) rlm_depth: u32,
  pub(crate) rlm_max_depth: u32,
  pub(crate) semantic_edges: Option<Arc<SemanticEdgeRecorder>>,
  pub(crate) closing: SessionClosing,
  pub(crate) settings: Arc<EukheSettings>,
  pub(crate) budget: Arc<BudgetGate>,
  pub(crate) checks: tokio::sync::broadcast::Sender<eukhe_types::daemon::agent_tree::CheckProgress>,
  pub(crate) polled: Mutex<HashSet<u64>>,
  pub(crate) harness: HarnessCell,
  pub(crate) place: Option<TreePlace>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TreeSpawn {
  pub(crate) place: TreePlace,
  pub(crate) units: Vec<String>,
  pub(crate) scope: Vec<bool>,
  pub(crate) slot: Slot,
}

impl TreeSpawn {
  pub(crate) fn root() -> Self {
    Self {
      place: tree::root_place(),
      units: vec![String::new()],
      scope: vec![true],
      slot: Slot::Root,
    }
  }

  pub(crate) fn workspace(&self) -> WorkspaceMode {
    match self.slot {
      Slot::Side { .. } | Slot::External => WorkspaceMode::Isolated,
      Slot::Help { .. } | Slot::Root => WorkspaceMode::Shared,
    }
  }

  fn handback(&self, session_id: &str, rlm_child_id: &str) -> RlmChildHandbackRequest {
    RlmChildHandbackRequest {
      session_id: session_id.to_owned(),
      rlm_child_id: rlm_child_id.to_owned(),
      units: self.units.clone(),
      scope: self.scope.clone(),
    }
  }
}

fn tree_spent(local: &Local, usage: Option<&Usage>) -> u64 {
  local
    .dimension
    .zip(usage)
    .map_or(0, |(dimension, usage)| tree::spent(usage, dimension))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChildTaskInput {
  pub(crate) prompt: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) model: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) thinking: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) spawned_by_request_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) max_depth: Option<u32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) tree: Option<TreeSpawn>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) owed: Option<OwedReport>,
  #[serde(default, skip_serializing_if = "ReportMode::is_inbox")]
  pub(crate) report: ReportMode,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) child: Option<u64>,
  #[serde(default, skip_serializing_if = "is_task")]
  pub(crate) kind: ChildMessageKind,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) details: Option<serde_json::Map<String, serde_json::Value>>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub(crate) user_entries: Vec<u64>,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub(crate) worker: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) accept: Option<AcceptanceSeed>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub(crate) items: Vec<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) queue_target: Option<super::worker_queue::QueueTarget>,
}

#[expect(
  clippy::trivially_copy_pass_by_ref,
  reason = "serde's skip_serializing_if passes the field by reference"
)]
fn is_task(kind: &ChildMessageKind) -> bool {
  *kind == ChildMessageKind::Task
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ReportMode {
  #[default]
  Inbox,
  Silent,
}

impl ReportMode {
  #[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
  )]
  fn is_inbox(&self) -> bool {
    *self == Self::Inbox
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OwedReport {
  pub(crate) child: u64,
  pub(crate) report: ChildReport,
  pub(crate) withdrawn: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub(crate) enum ChildCheckpoint {
  Spawn,
  Prompt,
  #[serde(rename_all = "camelCase")]
  Watch {
    poll: u64,
    next_poll_at: f64,
    #[serde(default)]
    vigil: Vigil,
  },
  Report {
    report: ChildReport,
    #[serde(default)]
    withdrawn: u32,
  },
}

pub(crate) type ChildTask = Task<ChildTaskInput, ChildCheckpoint, ChildStatus, ()>;
type Runtime = TaskRuntime<ChildTaskInput, ChildCheckpoint, ChildStatus, ()>;
type Running = RunningTask<ChildTaskInput, ChildCheckpoint, ChildStatus>;
type Next = NextTaskState<ChildCheckpoint, ChildStatus>;

pub(super) fn child_options(conversation_id: ConversationId) -> TaskOptions {
  TaskOptions {
    ownership: TaskOwnership::Conversation,
    conversation_id: Some(conversation_id),
    background: Some(true),
    abandon_on_restart: None,
  }
}

pub(crate) fn report_request_id(task_id: TaskId, ordinal: u32) -> String {
  format!("rlm:{task_id}:report:{ordinal}")
}

fn host_key(task_id: TaskId, verb: &str) -> String {
  format!("rlm:{task_id}:{verb}")
}

fn cancel_request(task_id: TaskId, session_id: &str, verb: &str) -> RlmChildCancelRequest {
  RlmChildCancelRequest {
    idempotency_key: host_key(task_id, verb),
    session_id: session_id.to_owned(),
  }
}

fn report_host_failure(
  runtime: &Runtime,
  task_id: TaskId,
  context: &str,
  call: anyhow::Result<()>,
) -> SessionResult<()> {
  if let Err(error) = call {
    runtime.report(SessionError::error(format!(
      "RLM child {task_id} {context}: {error:#}"
    )))?;
  }
  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fate<S> {
  Queued(S),
  Withdrawn,
  Placed,
  Read,
}

impl<S> Fate<S> {
  pub(crate) fn of(state: &SubmissionState, submission: S) -> Self {
    if state.entry().is_some() {
      Self::Placed
    } else if state.status() == SubmissionStatus::Queued {
      Self::Queued(submission)
    } else {
      Self::Withdrawn
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReportStep<S> {
  Submit(u32),
  Wait(S),
  Again(u32),
  Done,
}

fn report_ordinal(withdrawn: u32) -> u32 {
  FIRST_REPORT_ORDINAL + withdrawn
}

fn withdrawn_of(ordinal: u64) -> SessionResult<u32> {
  u32::try_from(ordinal)
    .ok()
    .and_then(|ordinal| ordinal.checked_sub(FIRST_REPORT_ORDINAL))
    .ok_or_else(|| SessionError::error(format!("a report ordinal out of range: {ordinal}")))
}

pub(crate) fn report_step<S>(
  withdrawn: u32,
  fate: Option<Fate<S>>,
) -> SessionResult<ReportStep<S>> {
  let (tag, queued) = match fate {
    None => (None, None),
    Some(Fate::Queued(submission)) => (Some(0), Some(submission)),
    Some(Fate::Withdrawn) => (Some(1), None),
    Some(Fate::Placed) => (Some(2), None),
    Some(Fate::Read) => (Some(3), None),
  };
  decide(
    Entry::Child,
    |request| {
      request
        .tag(1)
        .optional(tag, Writer::tag)
        .nat(u64::from(report_ordinal(withdrawn)));
    },
    |reply| {
      Ok(match reply.tag_of(4, "a report move")? {
        0 => withdrawn_of(reply.nat()?)
          .map(report_ordinal)
          .map(ReportStep::Submit),
        1 => queued.map(ReportStep::Wait).ok_or_else(|| {
          SessionError::error("the RLM child report move waits on no queued submission")
        }),
        2 => withdrawn_of(reply.nat()?).map(ReportStep::Again),
        _ => Ok(ReportStep::Done),
      })
    },
  )
}

fn owed_on_abort(
  checkpoint: &ChildCheckpoint,
  child: TaskId,
  row: &ChildRow,
  cancelled: bool,
) -> SessionResult<Option<OwedReport>> {
  let pending = match checkpoint {
    ChildCheckpoint::Report { report, withdrawn } => Some((report, *withdrawn)),
    ChildCheckpoint::Spawn | ChildCheckpoint::Prompt | ChildCheckpoint::Watch { .. } => None,
  };
  let owed = decide(
    Entry::Child,
    |request| {
      request.tag(2);
      if let Some((report, withdrawn)) = pending {
        let kind = match report {
          ChildReport::CompletedWithoutReply { .. } | ChildReport::Stopped { .. } => 0,
          ChildReport::Failed {
            failure: Some(ChildFailure::Stalled),
            ..
          } => 3,
          ChildReport::Failed {
            failure: Some(ChildFailure::Unreachable),
            ..
          } => 4,
          ChildReport::Failed { .. } => 1,
          ChildReport::Cancelled { .. } => 2,
        };
        request
          .tag(1)
          .tag(kind)
          .nat(u64::from(report_ordinal(withdrawn)));
      } else {
        request.tag(0).none().nat(0).nat(0);
      }
      request.bool(cancelled);
    },
    |reply| {
      Ok(match reply.tag_of(3, "a child task's phase")? {
        0 => {
          get_clock(reply)?;
          Err(SessionError::error(
            "the RLM child abort left the task watching",
          ))
        }
        1 => Ok(Some((get_report(reply)?, reply.nat()?))),
        _ => Ok(None),
      })
    },
  )?;
  let Some((kind, ordinal)) = owed else {
    return Ok(None);
  };
  let withdrawn = withdrawn_of(ordinal)?;
  let report = match (pending, kind) {
    (Some((report, _)), _) => report.clone(),
    (None, Report::Cancelled) => ChildReport::Cancelled {
      session_name: row.session_name.clone(),
      reason: Some(DELETED_BY_PARENT.to_owned()),
      handback: row.handback.clone(),
    },
    (None, Report::Completed | Report::Failed | Report::Stalled | Report::Unreachable) => {
      return Err(SessionError::error(
        "the RLM child abort owes a report other than cancelled",
      ))
    }
  };
  Ok(Some(OwedReport {
    child: child.get(),
    report,
    withdrawn,
  }))
}

pub(crate) fn child_task(services: &Arc<ChildrenServices>) -> ChildTask {
  fn phase<F>(
    services: &Arc<ChildrenServices>,
    run: fn(Arc<ChildrenServices>, Running, Runtime, Context) -> F,
  ) -> impl Fn(Running, Runtime, Context) -> F {
    let services = Arc::clone(services);
    move |task, runtime, cx| run(Arc::clone(&services), task, runtime, cx)
  }
  define_task(
    TaskDefinition::new(
      CHILD_TASK_KIND,
      2,
      |input: &ChildTaskInput| {
        Ok(if let Some(owed) = &input.owed {
          ChildCheckpoint::Report {
            report: owed.report.clone(),
            withdrawn: owed.withdrawn,
          }
        } else if input.child.is_some() {
          ChildCheckpoint::Prompt
        } else {
          ChildCheckpoint::Spawn
        })
      },
      phase(services, abort),
    )
    .migrate(|input, checkpoint, _version| {
      let checkpoint = if checkpoint.get("phase").and_then(JsonValue::as_str) == Some("report") {
        fresh_watch(0, 0.0)
      } else {
        from_json(checkpoint)?
      };
      Ok(Migrated {
        input: from_json(input)?,
        checkpoint,
      })
    })
    .phase("spawn", phase(services, spawn))
    .phase("prompt", phase(services, prompt))
    .phase("watch", phase(services, watch))
    .phase("report", phase(services, report)),
  )
}

fn fresh_watch(poll: u64, next_poll_at: f64) -> ChildCheckpoint {
  ChildCheckpoint::Watch {
    poll,
    next_poll_at,
    vigil: Vigil::default(),
  }
}

fn phase_mismatch(phase: &str) -> SessionError {
  SessionError::error(format!("RLM child {phase} phase without its checkpoint"))
}

async fn interruptible<F: Future>(signal: &AbortSignal, work: F) -> SessionResult<F::Output> {
  tokio::select! {
      value = work => Ok(value),
      reason = signal.cancelled() => Err(SessionError::Aborted(reason)),
  }
}

impl ChildrenServices {
  async fn release(&self, runtime: &Runtime, session_id: &str) -> SessionResult<()> {
    if let Err(error) = super::budget::give_back(&self.budget, session_id).await {
      runtime.report(error)?;
    }
    Ok(())
  }

  async fn cancel(
    &self,
    runtime: &Runtime,
    task_id: TaskId,
    session_id: &str,
    context: &str,
  ) -> SessionResult<()> {
    let request = cancel_request(task_id, session_id, "cancel");
    report_host_failure(
      runtime,
      task_id,
      &format!("cancel{context}"),
      self.host.cancel(request).await,
    )
  }
}

fn task_ids(task: &Running) -> (TaskId, TaskId) {
  let request_id = task
    .input
    .owed
    .as_ref()
    .map_or_else(|| task.id.erase(), |owed| TaskId::from_number(owed.child));
  let row_id = task.input.child.map_or(request_id, TaskId::from_number);
  (row_id, request_id)
}

fn served_child(services: &ChildrenServices, task: &Running) -> (TaskId, RlmChildIdentity) {
  let (row_id, _) = task_ids(task);
  (row_id, child_identity(&services.parent_session_id, row_id))
}

async fn require_row(
  runtime: &Runtime,
  conversation_id: ConversationId,
  row_id: TaskId,
  cx: &Context,
) -> SessionResult<ChildRow> {
  read_children(runtime, conversation_id, cx)
    .await?
    .children
    .swap_remove(&row_id.to_string())
    .ok_or_else(|| missing_row(row_id))
}

async fn spawn(
  services: Arc<ChildrenServices>,
  task: Running,
  runtime: Runtime,
  cx: Context,
) -> SessionResult<()> {
  let (task_id, identity) = served_child(&services, &task);
  let row = require_row(&runtime, task.conversation_id, task_id, &cx).await?;
  let requeue_input = task.input.queue_target.as_ref().map(|_| task.input.clone());
  let parent_session_id = services.parent_session_id.clone();
  let spawn_max_depth = task.input.max_depth.unwrap_or(services.rlm_max_depth);
  kill_point("spawn", "intended");
  let request = RlmChildSpawnRequest {
    idempotency_key: host_key(task_id, "spawn"),
    child: identity,
    name: row.session_name,
    prompt: task.input.prompt,
    model: task.input.model,
    thinking: task.input.thinking,
    depth: services.rlm_depth + 1,
    max_depth: task.input.max_depth.unwrap_or(services.rlm_max_depth),
    spawned_by_request_id: task.input.spawned_by_request_id,
    parent_task_id: task_id.to_string(),
    workspace: task
      .input
      .tree
      .as_ref()
      .map_or(WorkspaceMode::Shared, TreeSpawn::workspace),
    worker: task.input.worker,
    acceptance: task.input.accept,
    tree: task.input.tree.as_ref().map(|tree| tree.place.clone()),
  };
  kill_point("spawn", "started");
  let spawned = services.host.spawn(request).await;
  if spawned.is_err() {
    services.release(&runtime, &row.session_id).await?;
  }
  let conversation_id = task.conversation_id;
  let tree = task.input.tree;
  runtime
    .commit(
      move |tx, _current| async move {
        match spawned {
          Ok(session) => {
            tx_update_row(&tx, conversation_id, task_id, |row| {
              row.started();
              row.active_session_id = Some(session.active_session_id);
              row.session_name = session.session_name;
              row.session_dir = Some(session.session_dir);
              row.model = Some(session.model);
            })
            .await?;
            Ok(Some(NextTaskState::Running {
              checkpoint: ChildCheckpoint::Prompt,
            }))
          }
          Err(error) => {
            tx_remove_row(&tx, conversation_id, task_id).await?;
            tx_settle(&tx, conversation_id, tree.as_ref(), None, &End::Cancelled).await?;
            if let Some(input) = &requeue_input {
              super::worker_queue::requeue_failed_spawn(
                &tx,
                conversation_id,
                input,
                &parent_session_id,
                spawn_max_depth,
              )
              .await?;
            }
            Ok(Some(Next::Terminal {
              outcome: TaskOutcome::Failed {
                error: TaskOutcomeError {
                  message: format!("{error:#}"),
                  detail: crate::execution::kernel::shared::host_failure_kind(&error)
                    .map(|kind| to_json(&ChildFailure::Provider { kind }))
                    .transpose()?,
                },
                result: None,
              },
            }))
          }
        }
      },
      &cx,
    )
    .await?;
  kill_point("spawn", "finished");
  Ok(())
}

async fn tx_settle(
  tx: &Tx,
  conversation_id: ConversationId,
  tree: Option<&TreeSpawn>,
  usage: Option<&Usage>,
  end: &End,
) -> SessionResult<()> {
  let Some(tree) = tree else {
    return Ok(());
  };
  let Some(local) = tree::tx_local(tx, conversation_id).await? else {
    return Ok(());
  };
  let settled = local.settle(tree.slot, tree_spent(&local, usage), end);
  if settled != local {
    tree::tx_put_local(tx, conversation_id, &settled).await?;
  }
  Ok(())
}

async fn prompt(
  services: Arc<ChildrenServices>,
  task: Running,
  runtime: Runtime,
  cx: Context,
) -> SessionResult<()> {
  let ChildCheckpoint::Prompt = task.checkpoint else {
    return Err(phase_mismatch("prompt"));
  };
  let task_id = task.id.erase();
  let (row_id, identity) = served_child(&services, &task);
  let mut images = Vec::new();
  for id in &task.input.user_entries {
    let Some(entry) = runtime.entry(EntryId::from_number(*id), &cx).await? else {
      return Err(::core::convert::Into::into(SessionError::error(format!(
        "The hand-over's user entry {id} is gone"
      ))));
    };
    images.extend(super::worker::entry_images(&entry));
  }
  let request = RlmChildPromptRequest {
    idempotency_key: host_key(task_id, "prompt"),
    session_id: identity.session_id.clone(),
    rlm_child_id: identity.rlm_child_id.clone(),
    prompt: task_text(&task.input.prompt, &task.input.items),
    kind: task.input.kind,
    row_id: task.input.child.map_or_else(
      || format!("spawn:{}", identity.rlm_child_id),
      |_| format!("task:{task_id}"),
    ),
    details: task.input.details,
    images,
  };
  let prompted = async {
    super::budget::relend(&services.budget, &identity.session_id).await?;
    if services.host.prompt(request.clone()).await.is_err() {
      services.host.prompt(request).await?;
    }
    anyhow::Ok(())
  }
  .await;
  if prompted.is_err() {
    services
      .cancel(
        &runtime,
        task_id,
        &identity.session_id,
        " after a failed prompt",
      )
      .await?;
    services.release(&runtime, &identity.session_id).await?;
  }
  let now = runtime.now()?;
  let conversation_id = task.conversation_id;
  let report = task.input.report;
  let tree = task.input.tree;
  runtime
    .commit(
      move |tx, _current| async move {
        let Err(error) = prompted else {
          return Ok(Some(Next::Running {
            checkpoint: fresh_watch(0, now),
          }));
        };
        let error = format!("{error:#}");
        let row = tx_update_row(&tx, conversation_id, row_id, |row| {
          row.failed(
            ChildFailure::Undelivered,
            error.clone(),
            None,
            !report.is_inbox(),
          );
        })
        .await?;
        tx_settle(
          &tx,
          conversation_id,
          tree.as_ref(),
          None,
          &End::Failed(Vec::new()),
        )
        .await?;
        Ok(Some(if report.is_inbox() {
          report_next(ChildReport::Failed {
            session_name: row.session_name,
            failure: Some(ChildFailure::Undelivered),
            error,
            handback: None,
            acceptance: None,
          })
        } else {
          completed(row.status())
        }))
      },
      &cx,
    )
    .await
}

fn completed(result: ChildStatus) -> Next {
  Next::Terminal {
    outcome: TaskOutcome::Completed { result },
  }
}

fn worker_task_definition(runtime: &Runtime) -> Option<Arc<dyn TaskDefinitionRef>> {
  runtime
    .registry()
    .task(CHILD_TASK_KIND)
    .map(AnyTask::as_definition_ref)
}

async fn dispatch_settled_worker(
  tx: &Tx,
  conversation_id: ConversationId,
  row: &ChildRow,
  worker_task: Option<&Arc<dyn TaskDefinitionRef>>,
  closing: &SessionClosing,
) -> SessionResult<()> {
  let Some(task) = worker_task else {
    return Ok(());
  };
  if row.worker && row.available() && !closing.begun().await {
    worker_queue::dispatch_after_worker(tx, conversation_id, task).await?;
  }
  Ok(())
}

fn report_next(report: ChildReport) -> Next {
  NextTaskState::Running {
    checkpoint: ChildCheckpoint::Report {
      report,
      withdrawn: 0,
    },
  }
}

enum Seen {
  Unsettled,
  Unreached {
    error: anyhow::Error,
  },
  Failed {
    failure: ChildFailure,
    error: String,
    acceptance: Option<RlmChildVerdict>,
  },
  Answered {
    answer_preview: Option<String>,
    acceptance: Option<RlmChildVerdict>,
    rejection: Option<String>,
    work: HandBack,
  },
}

fn watched_next(
  call: Call,
  seen: Seen,
  poll: u64,
  now: f64,
  row: &mut ChildRow,
  stall: std::time::Duration,
) -> SessionResult<Next> {
  let (why, reports) = match call {
    Call::Watches(vigil) => {
      let delay = if vigil.failures == 0 {
        0.0
      } else {
        WATCH_POLL_INTERVAL_MS * 2_f64.powf(f64::from(vigil.failures))
      };
      return Ok(NextTaskState::Running {
        checkpoint: ChildCheckpoint::Watch {
          poll: poll + 1,
          next_poll_at: now + delay,
          vigil,
        },
      });
    }
    Call::Reports(report) => (Some(report), true),
    Call::Settles(why) => (why, false),
  };
  let report = match (seen, why) {
        (Seen::Answered { answer_preview, acceptance, rejection, work }, None | Some(Report::Completed | Report::Failed)) => {
            let pending_stopped = match &work {
                HandBack::Finished => None,
                HandBack::Stopped(stopped) => Some(stopped.clone()),
            };
            row.answered(answer_preview.clone(), acceptance.clone(), pending_stopped);
            match (rejection, &row.handback, work) {
                (Some(error), _, _) => {
                    row.reject_answer(ChildFailure::Acceptance, error.clone());
                    ChildReport::Failed {
                        session_name: row.session_name.clone(),
                        failure: Some(ChildFailure::Acceptance),
                        error,
                        handback: None,
                        acceptance: acceptance.or_else(|| row.run.acceptance().cloned()),
                    }
                }
                (_, Some(outcome @ HandbackOutcome::Failed { .. }), _) => ChildReport::Failed {
                    session_name: row.session_name.clone(),
                    failure: Some(ChildFailure::Handback),
                    error: outcome.text(),
                    handback: None,
                    acceptance,
                },
                (_, _, HandBack::Finished) => ChildReport::CompletedWithoutReply {
                    session_name: row.session_name.clone(),
                    last_assistant_text_preview: answer_preview,
                    handback: row.handback.clone(),
                    acceptance,
                },
                (_, _, HandBack::Stopped(stopped)) => ChildReport::Stopped {
                    session_name: row.session_name.clone(),
                    stopped,
                    last_assistant_text_preview: answer_preview,
                    handback: row.handback.clone(),
                    acceptance,
                },
            }
        }
        (Seen::Failed { failure, error, acceptance }, Some(Report::Failed)) => {
            watch_failed(row, failure, error, acceptance)
        }
        (Seen::Unsettled | Seen::Unreached { .. }, Some(Report::Stalled)) => watch_failed(
                row,
                ChildFailure::Stalled,
                format!(
                    "RLM child showed no progress for {} s and was stopped",
                    stall.as_secs_f64()
                ),
                None,
        ),
        (Seen::Unreached { error }, Some(Report::Unreachable)) => watch_failed(
            row,
            ChildFailure::Unreachable,
            format!(
                "RLM child could not be reached in {CHILD_POLL_FAILURES} polls in a row and was stopped: {error:#}"
            ),
            None,
        ),
        (Seen::Answered { .. } | Seen::Failed { .. } | Seen::Unsettled | Seen::Unreached { .. }, _) => {
            return Err(SessionError::error(format!(
                "the RLM child watch's call ({why:?}) does not fit its poll"
            )))
        }
    };
  Ok(if reports {
    report_next(report)
  } else {
    row.settle();
    completed(row.status())
  })
}

fn watch_failed(
  row: &mut ChildRow,
  failure: ChildFailure,
  error: String,
  acceptance: Option<RlmChildVerdict>,
) -> ChildReport {
  row.failed(failure, error.clone(), acceptance.clone(), false);
  ChildReport::Failed {
    session_name: row.session_name.clone(),
    failure: Some(failure),
    error,
    handback: row.handback.clone(),
    acceptance,
  }
}

async fn watch(
  services: Arc<ChildrenServices>,
  task: Running,
  runtime: Runtime,
  cx: Context,
) -> SessionResult<()> {
  let ChildCheckpoint::Watch {
    poll,
    next_poll_at,
    vigil,
  } = task.checkpoint
  else {
    return Err(phase_mismatch("watch"));
  };
  let started = runtime.now()?;
  let task_id = task.id.erase();
  let first_poll = services
    .polled
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .insert(task_id.get());
  if !first_poll {
    runtime.sleep(next_poll_at, &cx).await?;
  }
  let (row_id, identity) = served_child(&services, &task);
  let signal = runtime.signal();
  let observed = interruptible(
    &signal,
    services.host.wait_settled(RlmChildWaitRequest {
      session_id: identity.session_id.clone(),
      rlm_child_id: identity.rlm_child_id.clone(),
      timeout_ms: WATCH_WAIT_SLICE_MS,
    }),
  )
  .await?;
  let now = runtime.now()?;
  let stall = services.settings.manager().get_subagent_stall();
  let report = task.input.report;
  let elapsed = if observed
    .as_ref()
    .is_ok_and(|observation| observation.state.paused())
  {
    0.0
  } else {
    (now - started).max(0.0)
  };
  let call = move |obs| verdict(vigil, stall.as_secs_f64() * 1000.0, elapsed, obs, report);
  let (usage, progress, answer, seen, called) = match observed {
    Ok(RlmChildObservation { state, usage }) => {
      let progress = match &state {
        RlmChildOutcome::Running { progress, .. }
        | RlmChildOutcome::Idle { progress, .. }
        | RlmChildOutcome::Answered { progress, .. }
        | RlmChildOutcome::Failed { progress, .. } => *progress,
      };
      let answer = match &state {
        RlmChildOutcome::Answered { answer, .. } => answer.clone(),
        RlmChildOutcome::Running { .. }
        | RlmChildOutcome::Idle { .. }
        | RlmChildOutcome::Failed { .. } => None,
      };
      let (seen, called) = match state {
        RlmChildOutcome::Running { .. } | RlmChildOutcome::Idle { .. } => {
          (Seen::Unsettled, Some(call(Obs::Busy { progress })))
        }
        RlmChildOutcome::Answered {
          answer_preview,
          acceptance,
          items,
          ..
        } => (
          Seen::Answered {
            answer_preview,
            rejection: match &acceptance {
              Some(verdict) if !verdict.label.passed() => {
                Some(format!("Child acceptance: {}", verdict.label.text()))
              }
              None if task.input.accept.is_some() => {
                Some("Child returned no verdict for its assigned acceptance checks".to_owned())
              }
              _ => None,
            },
            acceptance,
            work: HandBack::of(&task.input.items, items.as_ref()),
          },
          None,
        ),
        RlmChildOutcome::Failed {
          failure,
          error,
          acceptance,
          ..
        } => (
          Seen::Failed {
            failure,
            error,
            acceptance,
          },
          Some(call(Obs::Broke)),
        ),
      };
      (usage, progress, answer, seen, called)
    }
    Err(error) => (
      None,
      None,
      None,
      Seen::Unreached { error },
      Some(call(Obs::Lost)),
    ),
  };
  if let Some(
    Call::Reports(Report::Stalled | Report::Unreachable)
    | Call::Settles(Some(Report::Stalled | Report::Unreachable)),
  ) = called
  {
    let request = |verb| cancel_request(task_id, &identity.session_id, verb);
    let cancelled = interruptible(&signal, services.host.cancel(request("cancel"))).await?;
    let stopped = interruptible(&signal, services.host.stop(request("stop"))).await?;
    for (verb, outcome) in [("cancel", cancelled), ("stop", stopped)] {
      report_host_failure(
        &runtime,
        task_id,
        &format!("{verb} after the watch gave up on it"),
        outcome,
      )?;
    }
  }
  let ended = !matches!(called, Some(Call::Watches(_)));
  let answered = called.is_none();
  let stopped = if let Seen::Answered {
    work: HandBack::Stopped(stopped),
    ..
  } = &seen
  {
    Some(stopped)
  } else {
    None
  };
  let tree_spawn = task.input.tree.as_ref();
  let redone = if let (
    Some(
      spawn @ TreeSpawn {
        slot: Slot::Side { dir },
        ..
      },
    ),
    true,
  ) = (tree_spawn, ended && !answered)
  {
    let redo = async {
      let Some(local) = tree::read_local(&runtime.hook_api(), task.conversation_id, &cx).await?
      else {
        return Ok(None);
      };
      let request = spawn.handback(&identity.session_id, &identity.rlm_child_id);
      let patch = measure(services.host.as_ref(), request).await;
      let failed = local.settle(
        spawn.slot,
        tree_spent(&local, usage.as_ref()),
        &End::Failed(patch),
      );
      let dir = *dir;
      let extra = if let Some(eukhe_bend::rules::agent_tree::Lim::Value(limit)) =
        local.crown().tree.at(&[dir]).map(|node| node.info().limit)
      {
        limit
      } else {
        0
      };
      let Ok(redone) = failed.redo(dir, extra) else {
        return Ok(None);
      };
      let failure = match &seen {
        Seen::Failed { error, .. } => error.as_str(),
        Seen::Unreached { error } => &format!("{error:#}"),
        Seen::Unsettled => "it showed no progress and was stopped",
        Seen::Answered { .. } => return Ok(None),
      };
      let prompt = RlmChildPromptRequest::task(
                host_key(task_id, "redo"),
                identity.session_id.clone(),
                identity.rlm_child_id.clone(),
                format!(
                    "Your previous run failed: {failure}\nYour workspace keeps your partial work. Continue the task from there:\n\n{}",
                    task_text(&task.input.prompt, &task.input.items)
                ),
            );
      if let Err(error) = services.host.prompt(prompt).await {
        runtime.report(SessionError::error(format!(
          "RLM child {task_id} redo prompt: {error:#}"
        )))?;
        return Ok(None);
      }
      Ok::<_, SessionError>(Some(redone))
    };
    interruptible(&signal, redo).await??
  } else {
    None
  };
  let ending = ended && redone.is_none();
  let rejected = matches!(
    seen,
    Seen::Answered {
      rejection: Some(_),
      ..
    }
  );
  if ending {
    services.release(&runtime, &identity.session_id).await?;
  }
  let writer = tree_spawn
    .filter(|spawn| spawn.workspace() == WorkspaceMode::Isolated)
    .map(|spawn| spawn.handback(&identity.session_id, &identity.rlm_child_id));
  let (handback, patch) = if !ending {
    (None, None)
  } else if let Some(request) = writer {
    if answered && !rejected {
      let mut integrated =
        interruptible(&signal, hand_back(services.host.as_ref(), request.clone())).await?;
      if let HandbackOutcome::Done { handback } = &mut integrated {
        let outcome = HandbackOutcome::Done {
          handback: handback.clone(),
        };
        let stopped = stopped.cloned();
        commit_row(&runtime, task.conversation_id, row_id, &cx, move |row| {
          row.handback = Some(outcome);
          row.note_stopped(stopped);
        })
        .await?;
        let request = RlmChildCheckRequest {
          handback: request,
          progress: services.checks.clone(),
        };
        let checks = interruptible(&signal, check(services.host.as_ref(), request)).await?;
        handback.child_check = checks.child_check;
        handback.parent_check = checks.parent_check;
        (Some(integrated), None)
      } else {
        let patch = interruptible(&signal, measure(services.host.as_ref(), request)).await?;
        (Some(integrated), Some(patch))
      }
    } else {
      let patch = interruptible(&signal, measure(services.host.as_ref(), request)).await?;
      if matches!(seen, Seen::Failed { .. }) {
        services
          .cancel(
            &runtime,
            task_id,
            &identity.session_id,
            " after its run failed",
          )
          .await?;
      }
      (None, Some(patch))
    }
  } else {
    (None, None)
  };
  let tree_spawn = task.input.tree;
  let recorder = services.semantic_edges.clone();
  let finished = stopped.is_none();
  let called = if rejected || matches!(handback, Some(HandbackOutcome::Failed { .. })) {
    Some(call(Obs::Broke))
  } else {
    called
  };
  let conversation_id = task.conversation_id;
  let tick_now = whole_ms(super::requests::now_ms());
  let late = Arc::new(Mutex::new(Vec::new()));
  let late_tasks = Arc::clone(&late);
  let worker_task = worker_task_definition(&runtime);
  let closing = services.closing.clone();
  runtime
    .commit(
      move |tx, _current| async move {
        let mut row = tx_row(&tx, conversation_id, row_id, task_id).await?;
        if let (true, Some(recorder)) = (answered, recorder) {
          let ledger = row
            .session_dir
            .as_deref()
            .map(|dir| std::path::Path::new(dir).join(SEMANTIC_EDGES_LEDGER_FILENAME));
          recorder.record_child_returned(
            &identity.session_id,
            ledger.as_deref().and_then(last_committed_request_id),
          );
        }
        if let Some(usage) = &usage {
          tx_attribute_usage(&tx, conversation_id, &mut row, usage).await?;
        }
        row.progress = progress.or(row.progress);
        if let Some(local) = redone {
          tree::tx_put_local(&tx, conversation_id, &local).await?;
          super::registry::tx_put_row(&tx, conversation_id, &row).await?;
          return Ok(Some(NextTaskState::Running {
            checkpoint: fresh_watch(poll + 1, now),
          }));
        }
        if ending {
          let end = if called.is_none() {
            let integrated = handback.as_ref().and_then(HandbackOutcome::integrated);
            End::Finished(integrated.map_or_else(Vec::new, |result| result.handback.patch.clone()))
          } else {
            End::Failed(patch.clone().unwrap_or_default())
          };
          row.handback = handback;
          row.patch = patch;
          tx_settle(
            &tx,
            conversation_id,
            tree_spawn.as_ref(),
            usage.as_ref(),
            &end,
          )
          .await?;
        }
        if tree_spawn.is_some() {
          if let Some(local) = tree::tx_local(&tx, conversation_id).await? {
            let (ticked, cancelled) = local.tick(tick_now);
            if ticked != local {
              tree::tx_put_local(&tx, conversation_id, &ticked).await?;
            }
            *late_tasks.lock().unwrap_or_else(PoisonError::into_inner) = cancelled;
          }
        }
        if answered {
          if let Some(answer) = answer {
            tx_put_answer(&tx, conversation_id, task_id, answer).await?;
          }
        }
        let called = called.unwrap_or_else(|| {
          call(Obs::Answered {
            replied: finished && row.replied_since_task,
          })
        });
        let next = watched_next(called, seen, poll, now, &mut row, stall)?;
        super::registry::tx_put_row(&tx, conversation_id, &row).await?;
        dispatch_settled_worker(&tx, conversation_id, &row, worker_task.as_ref(), &closing).await?;
        Ok(Some(next))
      },
      &cx,
    )
    .await?;
  let late = std::mem::take(&mut *late.lock().unwrap_or_else(PoisonError::into_inner));
  if let Some(harness) = services.harness.get() {
    for id in late {
      harness.abort_task(TaskId::from_number(id), &cx).await?;
    }
  }
  Ok(())
}

#[tracing::instrument(skip(host))]
async fn hand_back(
  host: &dyn RlmSubagentHost,
  request: RlmChildHandbackRequest,
) -> HandbackOutcome {
  match host.hand_back(request).await {
    Err(error) => HandbackOutcome::Failed {
      error: format!("{error:#}"),
    },
    Ok(None) => HandbackOutcome::Failed {
      error: "the isolated writer's workspace is missing".to_owned(),
    },
    Ok(Some(handback)) => HandbackOutcome::Done {
      handback: Box::new(RlmChildHandback {
        handback,
        child_check: CheckRun::Pending,
        parent_check: CheckRun::Pending,
      }),
    },
  }
}

async fn commit_row(
  runtime: &Runtime,
  conversation_id: ConversationId,
  row_id: TaskId,
  cx: &Context,
  change: impl FnOnce(&mut ChildRow) + Send + 'static,
) -> SessionResult<()> {
  runtime
    .commit(
      move |tx, _current| async move {
        tx_update_row(&tx, conversation_id, row_id, change).await?;
        Ok(None)
      },
      cx,
    )
    .await
}

#[tracing::instrument(skip_all)]
async fn check(host: &dyn RlmSubagentHost, request: RlmChildCheckRequest) -> HandbackChecks {
  (host.check(request).await).map_or_else(
    |error| {
      let error = format!("{error:#}");
      HandbackChecks {
        child_check: CheckRun::NotRun {
          error: error.clone(),
        },
        parent_check: CheckRun::NotRun { error },
      }
    },
    |checks| {
      checks.unwrap_or(HandbackChecks {
        child_check: CheckRun::None,
        parent_check: CheckRun::None,
      })
    },
  )
}

#[tracing::instrument(skip(host))]
async fn measure(host: &dyn RlmSubagentHost, request: RlmChildHandbackRequest) -> Patch {
  host
    .measure(request)
    .await
    .unwrap_or_else(|error| {
      tracing::warn!(error = %format!("{error:#}"), "measuring a child's partial patch");
      None
    })
    .unwrap_or_default()
}

async fn report(
  services: Arc<ChildrenServices>,
  task: Running,
  runtime: Runtime,
  cx: Context,
) -> SessionResult<()> {
  let (task_id, report_id) = task_ids(&task);
  let conversation_id = task.conversation_id;
  let ChildCheckpoint::Report { report, withdrawn } = task.checkpoint else {
    return Err(phase_mismatch("report"));
  };
  let owner = || async {
    runtime
      .conversation(conversation_id, &cx)
      .await?
      .ok_or_else(|| {
        SessionError::error(format!(
          "RLM child task {} lost its conversation {conversation_id}",
          task.id
        ))
      })
  };
  let signal = runtime.signal();
  let mut fate: Option<Fate<Arc<dyn Submission>>> = None;
  let again = loop {
    let read = read_children(&runtime.hook_api(), conversation_id, &cx)
      .await?
      .children
      .get(&task_id.to_string())
      .is_some_and(ChildRow::read);
    if read {
      fate = Some(match fate {
        None | Some(Fate::Withdrawn | Fate::Read) => Fate::Read,
        Some(Fate::Placed) => Fate::Placed,
        Some(Fate::Queued(submission)) => match submission.abort(&cx).await? {
          SubmissionAbort::Aborted => Fate::Read,
          SubmissionAbort::AlreadyPlaced => Fate::Placed,
          SubmissionAbort::Settled => {
            if submission.status(&cx).await?.state.entry().is_some() {
              Fate::Placed
            } else {
              Fate::Read
            }
          }
        },
      });
    }
    fate = Some(match report_step(withdrawn, fate)? {
      ReportStep::Submit(ordinal) => {
        let conversation = owner().await?;
        if withdrawn > 0 {
          interruptible(&signal, conversation.wait_for_idle(&cx)).await??;
        }
        let draft = InputSubmissionDraft {
          request_id: Some(report_request_id(report_id, ordinal)),
          content: UserContent::Text(report.text()),
          when_busy: Some(WhenBusy::FollowUp),
          origin: report.origin(),
          entry: None,
        };
        let Some(submitted) = services
          .closing
          .admit(|| conversation.submit(draft, &cx))
          .await
        else {
          return Err(SessionError::Aborted(signal.cancelled().await));
        };
        let submission = submitted?;
        let id = submission.id();
        commit_row(&runtime, conversation_id, task_id, &cx, move |row| {
          row.settle();
          row.report_submission = Some(id);
        })
        .await?;
        Fate::Queued(submission)
      }
      ReportStep::Wait(submission) => {
        let settled = interruptible(&signal, submission.wait(&cx)).await??;
        Fate::of(&settled.state, submission)
      }
      ReportStep::Again(withdrawn) => break Some(withdrawn),
      ReportStep::Done => break None,
    });
  };
  let worker_task = worker_task_definition(&runtime);
  let closing = services.closing.clone();
  runtime
    .commit(
      move |tx, _current| async move {
        if let Some(withdrawn) = again {
          return Ok(Some(NextTaskState::Running {
            checkpoint: ChildCheckpoint::Report { report, withdrawn },
          }));
        }
        let row = tx_update_row(&tx, conversation_id, task_id, |row| {
          row.settle();
          row.report_submission = None;
        })
        .await?;
        let status = row.status();
        dispatch_settled_worker(&tx, conversation_id, &row, worker_task.as_ref(), &closing).await?;
        Ok(Some(completed(status)))
      },
      &cx,
    )
    .await
}

async fn abort(
  services: Arc<ChildrenServices>,
  task: Running,
  runtime: Runtime,
  cx: Context,
) -> SessionResult<()> {
  let (row_id, task_id) = task_ids(&task);
  let row = require_row(&runtime, task.conversation_id, row_id, &cx).await?;
  let running = !row.status().is_terminal();
  let prompt_admissible = !matches!(task.checkpoint, ChildCheckpoint::Spawn);
  let deleted = row.delete_requested();
  if running && prompt_admissible && !deleted {
    services
      .cancel(&runtime, task_id, &row.session_id, "")
      .await?;
  }
  if !matches!(task.checkpoint, ChildCheckpoint::Report { .. }) {
    services.release(&runtime, &row.session_id).await?;
  }
  let writer = task
    .input
    .tree
    .as_ref()
    .filter(|spawn| running && spawn.workspace() == WorkspaceMode::Isolated);
  let integrated = row
    .handback
    .as_ref()
    .filter(|_| running)
    .and_then(HandbackOutcome::cut_checks);
  let patch = match (writer, &integrated) {
    (Some(spawn), None) if prompt_admissible => Some(
      measure(
        services.host.as_ref(),
        spawn.handback(&row.session_id, &row.rlm_child_id),
      )
      .await,
    ),
    (Some(spawn), Some(_)) => {
      let request = spawn.handback(&row.session_id, &row.rlm_child_id);
      report_host_failure(
        &runtime,
        task_id,
        "checkout close",
        services.host.close(request).await,
      )?;
      None
    }
    (None, _) | (Some(_), None) => None,
  };
  let end = integrated.as_ref().map_or(End::Cancelled, |handback| {
    End::Finished(handback.handback.patch.clone())
  });
  let owed = if task.input.report.is_inbox() {
    owed_on_abort(&task.checkpoint, task_id, &row, deleted && running)?
  } else {
    None
  };
  let mut input = task.input;
  let reporter = if let Some(owed) = owed {
    let Some(definition) = runtime
      .registry()
      .task(CHILD_TASK_KIND)
      .map(AnyTask::as_definition_ref)
    else {
      return Err(::core::convert::Into::into(SessionError::error(format!(
        "{CHILD_TASK_KIND} is not defined"
      ))));
    };
    input.owed = Some(owed);
    Some((definition, to_json(&input)?))
  } else {
    None
  };
  let reason = if deleted {
    DELETED_BY_PARENT
  } else {
    CANCELLED_BY_USER
  };
  let conversation_id = task.conversation_id;
  let usage = row.usage;
  let tree_spawn = input.tree;
  let worker_task = worker_task_definition(&runtime);
  let closing = services.closing.clone();
  runtime
    .commit(
      move |tx, _current| async move {
        let reporter = if let Some((definition, input)) = reporter {
          Some(
            tx.create_task(definition, input, child_options(conversation_id))
              .await?,
          )
        } else {
          None
        };
        if running {
          tx_settle(
            &tx,
            conversation_id,
            tree_spawn.as_ref(),
            usage.as_ref(),
            &end,
          )
          .await?;
        }
        let settled = reporter.is_none();
        let row = tx_update_row(&tx, conversation_id, row_id, |row| {
          match integrated {
            Some(handback) => {
              row.integrated();
              row.handback = Some(HandbackOutcome::Done {
                handback: Box::new(handback),
              });
            }
            None => {
              row.cancelled(reason.to_owned());
            }
          }
          if patch.is_some() {
            row.patch = patch;
          }
          row.reporter = reporter.map(TaskId::get);
          row.with_settled(settled);
        })
        .await?;
        let status = row.status();
        dispatch_settled_worker(&tx, conversation_id, &row, worker_task.as_ref(), &closing).await?;
        Ok(Some(NextTaskState::Terminal {
          outcome: TaskOutcome::Aborted {
            reason: Some(reason.to_owned()),
            result: Some(status),
          },
        }))
      },
      &cx,
    )
    .await
}

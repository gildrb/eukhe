//! The `eukhe.rlm.child` durable task: one per spawned child, background and
//! owned by the spawning conversation, so a child's lifecycle survives a
//! parent restart (the old daemon settle watcher died with the worker).
//!
//! Phases: `spawn` (host create under the identity derived from the task
//! id), `prompt` (at once, while the spawning tool call may still run),
//! `watch` (host long-poll; a pause between polls, which a reopened
//! parent's first poll skips; child usage attributed per poll; the watch's
//! clock ([`Vigil`]) reports a child with no progress for
//! `subagentStallMs` as stalled and one whose polls fail
//! [`CHILD_POLL_FAILURES`] times in a row as unreachable), `report` (a
//! follow-up input to the parent with a request id, so a rerun cannot
//! report twice, held until it reaches the parent's transcript and
//! submitted again under the next id when the inbox withdraws it), then
//! terminal. Abort cancels the child's run and delivers the report a
//! delete owes. `bend/child.bend` models the phases (LAWS.bend H5); their
//! decisions ([`watched_next`], [`report_step`], [`owed_on_abort`]) are
//! the compiled core's (entry `child`).
//!
//! A session with a budget shares it with each child ([`super::budget`],
//! spec B4): a child draws from its parent's account, or holds the
//! allotment its spawn named; the prompt phase makes sure the child is in
//! the account, and the end of the child's run (a failed spawn or prompt,
//! the watch's last poll, an abort) gives its budget back.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_bend::rules::agent_tree::Patch;
use eukhe_bend::wire::Writer;
use eukhe_bend::{decide, Entry};
use eukhe_chord::context::{AbortSignal, Context};
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_durable::harness::types::{InputSubmissionDraft, Submission, SubmissionAbort, WhenBusy};
use eukhe_durable::session::{SessionError, SessionResult, Tx};
use eukhe_durable::tasks::{
    define_task, AnyTask, Migrated, NextTaskState, RunningTask, Task, TaskDefinition, TaskRuntime,
};
use eukhe_durable::types::{
    ConversationId, EntryId, SubmissionState, SubmissionStatus, TaskId, TaskOptions, TaskOutcome,
    TaskOutcomeError, TaskOwnership,
};
use eukhe_types::acceptance::AcceptanceSeed;
use eukhe_types::daemon::agent_tree::TreePlace;
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::{Usage, UserContent};
use eukhe_types::platform::kill_point::kill_point;
use serde::{Deserialize, Serialize};

use super::host::{
    ChildMessageKind, HandbackChecks, RlmChildCancelRequest, RlmChildCheckRequest,
    RlmChildHandback, RlmChildHandbackRequest, RlmChildIdentity, RlmChildObservation,
    RlmChildPromptRequest, RlmChildRunState, RlmChildSpawnRequest, RlmChildVerdict,
    RlmChildWaitRequest, RlmSubagentHost,
};
use super::notice::{ChildReport, DELETED_BY_PARENT};
use super::registry::{
    child_identity, missing_row, read_children, tx_attribute_usage, tx_remove_row, tx_row,
    tx_update_row, ChildRow, ChildStatus, HandbackOutcome,
};
use super::requests::whole_ms;
use super::tree::{self, End, Local, Slot};
use super::watch::{get_clock, get_report, verdict, Call, Obs, Report, Vigil, CHILD_POLL_FAILURES};
use super::work_list::{task_text, HandBack};
use crate::child_workspace::{CheckRun, WorkspaceMode};
use crate::durable::budget::BudgetGate;
use crate::durable::deps::{HarnessCell, SessionClosing};
use crate::durable::observe::semantic_edges::{
    last_committed_request_id, SemanticEdgeRecorder, SEMANTIC_EDGES_LEDGER_FILENAME,
};
use crate::durable::settings::EukheSettings;

/// The task kind.
pub(crate) const CHILD_TASK_KIND: &str = "eukhe.rlm.child";
/// One long-poll slice of the settle watch.
pub(crate) const WATCH_WAIT_SLICE_MS: u64 = 60_000;
/// Re-poll cadence after a slice ends without a settled child; each failed
/// poll in a row doubles it, so the failed polls that report a child
/// unreachable span a minute and more (a restarting worker is back by
/// then).
pub(crate) const WATCH_POLL_INTERVAL_MS: f64 = 2_000.0;
/// The error text of a run the user cancelled (no notice is owed).
const CANCELLED_BY_USER: &str = "Cancelled by user";
/// Ordinal of a report's first submission; each redelivery of a withdrawn
/// submission takes the next one.
const FIRST_REPORT_ORDINAL: u32 = 1;

/// What the child-task phases need from the session.
pub(crate) struct ChildrenServices {
    pub(crate) host: Arc<dyn RlmSubagentHost>,
    pub(crate) parent_session_id: String,
    /// This (the parent) session's depth; children run one deeper.
    pub(crate) rlm_depth: u32,
    pub(crate) rlm_max_depth: u32,
    /// The parent's semantic-edge recorder: a settled child's return is
    /// claimed on it before its notice (TS `recordChildReturned`).
    pub(crate) semantic_edges: Option<Arc<SemanticEdgeRecorder>>,
    /// The parent's closing gate: a closing parent admits no report.
    pub(crate) closing: SessionClosing,
    /// The session settings: `subagentStallMs`, the blocking budget.
    pub(crate) settings: Arc<EukheSettings>,
    /// The session's budget: a child draws from it (or is carved an
    /// allotment out of it) and gives it back when the child's task ends
    /// ([`super::budget`]).
    pub(crate) budget: Arc<BudgetGate>,
    /// The session's check feed: each hand-back check's reports.
    pub(crate) checks:
        tokio::sync::broadcast::Sender<eukhe_types::daemon::agent_tree::CheckProgress>,
    /// The child tasks whose watch polled since this session opened (by
    /// task id): the pause before a re-poll is this session's own.
    pub(crate) polled: Mutex<HashSet<u64>>,
    /// The session's Harness: a tick of the tree aborts the tasks of the
    /// children past their deadline.
    pub(crate) harness: HarnessCell,
    /// The session's place in the agent tree; `None`: outside or above it.
    pub(crate) place: Option<TreePlace>,
}

/// Where a child task's child sits in the agent tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TreeSpawn {
    /// The child's place, as its session reads it.
    pub(crate) place: TreePlace,
    /// The units its scope masks (paths relative to the workspace root).
    pub(crate) units: Vec<String>,
    pub(crate) scope: Vec<bool>,
    pub(crate) slot: Slot,
}

impl TreeSpawn {
    /// Main's root: the whole workspace, outside main's (absent) crown.
    pub(crate) fn root() -> Self {
        Self {
            place: tree::root_place(),
            units: vec![String::new()],
            scope: vec![true],
            slot: Slot::Root,
        }
    }

    /// Where the child works: a writer of a split in its own
    /// copy-on-write copy; a help leaf (read-only) and main's root (main
    /// writes nothing) in the parent's directory.
    pub(crate) fn workspace(&self) -> WorkspaceMode {
        match self.slot {
            Slot::Side { .. } | Slot::External => WorkspaceMode::Isolated,
            Slot::Help { .. } | Slot::Root => WorkspaceMode::Shared,
        }
    }

    /// The hand-back (or measure) request of the child `session_id`.
    fn handback(&self, session_id: &str, rlm_child_id: &str) -> RlmChildHandbackRequest {
        RlmChildHandbackRequest {
            session_id: session_id.to_owned(),
            rlm_child_id: rlm_child_id.to_owned(),
            units: self.units.clone(),
            scope: self.scope.clone(),
        }
    }
}

/// What the child spent in the session crown's dimension.
fn tree_spent(local: &Local, usage: Option<&Usage>) -> u64 {
    local
        .dimension
        .zip(usage)
        .map_or(0, |(dimension, usage)| tree::spent(usage, dimension))
}

/// Input of one child task (the validated `rlm.spawn` request).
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
    /// The depth bound in force at the spawn (a runtime override or the
    /// configured bound); `None` on tasks admitted before it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) max_depth: Option<u32>,
    /// The child's place in the agent tree (its workspace follows from
    /// it); `None` on tasks admitted before the tree (the shared
    /// workspace, no hand-back).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tree: Option<TreeSpawn>,
    /// Set on a task that carries the report an aborted child task owed:
    /// it starts in the report phase. An abort cannot wait for the parent
    /// to place a report, so it hands the report to this task, which the
    /// abort does not reach.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) owed: Option<OwedReport>,
    /// Whether the settled child reports to the parent's inbox (absent in
    /// tasks admitted before it: the inbox).
    #[serde(default, skip_serializing_if = "ReportMode::is_inbox")]
    pub(crate) report: ReportMode,
    /// Set on a re-task (`assign`) of the existing child of this spawn
    /// task: the task starts in the prompt phase on that child; its row
    /// and identity are that task's, while this task's own id names its
    /// prompt and its report's request ids.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) child: Option<u64>,
    /// What the prompt is to the child (a re-task may carry the user's
    /// context or redirect to an idle child); absent: a task.
    #[serde(default, skip_serializing_if = "is_task")]
    pub(crate) kind: ChildMessageKind,
    /// More details of the prompt's row (`userMessages`, `note`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) details: Option<serde_json::Map<String, serde_json::Value>>,
    /// The parent's user entries (entry ids, in order) a hand-over carries:
    /// their images go with the prompt, read from the transcript when the
    /// prompt goes out (the task input holds no image bytes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) user_entries: Vec<u64>,
    /// The child is a worker of a main session (`sessionShape`
    /// `main-worker`): it keeps a chat of its own and gets the worker
    /// doctrine, and main's worker tools reach it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) worker: bool,
    /// The checks the child's task starts with (`rlm.spawn`'s `accept`),
    /// set by this parent as their owner when the child is created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) accept: Option<AcceptanceSeed>,
    /// The items of the child's work list (a split half's `items`): it
    /// hands back stopped while one is not accounted done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) items: Vec<String>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
fn is_task(kind: &ChildMessageKind) -> bool {
    *kind == ChildMessageKind::Task
}

/// Where a settled child's outcome goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ReportMode {
    /// A follow-up input to the parent (the `rlm.spawn` default).
    #[default]
    Inbox,
    /// Only the registry row: the spawner reads the outcome itself (a
    /// dynamic workflow's agents), and the row keeps the full answer.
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

/// A report an aborted child task hands on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OwedReport {
    /// The child task the report is of: its registry row and the report's
    /// request ids are that task's.
    pub(crate) child: u64,
    pub(crate) report: ChildReport,
    /// Submissions the parent withdrew so far.
    pub(crate) withdrawn: u32,
}

/// Checkpoint of one child task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub(crate) enum ChildCheckpoint {
    Spawn,
    Prompt,
    #[serde(rename_all = "camelCase")]
    Watch {
        poll: u64,
        /// Harness clock before which the next poll of this session does
        /// not start (a reopened parent's first poll runs at once).
        next_poll_at: f64,
        /// The watch's clock on the child (absent in checkpoints stored
        /// before it: a fresh clock).
        #[serde(default)]
        vigil: Vigil,
    },
    Report {
        report: ChildReport,
        /// Submissions of the report the parent's inbox withdrew before
        /// placing them; the next one takes the next request id.
        #[serde(default)]
        withdrawn: u32,
    },
}

/// The task definition: `Task<input, checkpoint, final status, no hooks>`.
pub(crate) type ChildTask = Task<ChildTaskInput, ChildCheckpoint, ChildStatus, ()>;
type Runtime = TaskRuntime<ChildTaskInput, ChildCheckpoint, ChildStatus, ()>;
type Running = RunningTask<ChildTaskInput, ChildCheckpoint, ChildStatus>;
type Next = NextTaskState<ChildCheckpoint, ChildStatus>;

/// A spawn, re-task or replacement reporter belongs to the conversation,
/// not to its calling tool.
pub(super) fn child_options(conversation_id: ConversationId) -> TaskOptions {
    TaskOptions {
        ownership: TaskOwnership::Conversation,
        conversation_id: Some(conversation_id),
        background: Some(true),
        abandon_on_restart: None,
    }
}

/// The follow-up request id of submission `ordinal` of the report of child
/// task `task_id`.
pub(crate) fn report_request_id(task_id: TaskId, ordinal: u32) -> String {
    format!("rlm:{task_id}:report:{ordinal}")
}

/// The idempotency key of the host request `verb` of child task `task_id`:
/// a rerun of the request names the same one, so the host runs it once.
fn host_key(task_id: TaskId, verb: &str) -> String {
    format!("rlm:{task_id}:{verb}")
}

/// The request that aborts (`cancel`) or stops (`stop`) the run of child
/// `session_id`, keyed by the child task `task_id` it serves.
fn cancel_request(task_id: TaskId, session_id: &str, verb: &str) -> RlmChildCancelRequest {
    RlmChildCancelRequest {
        idempotency_key: host_key(task_id, verb),
        session_id: session_id.to_owned(),
    }
}

/// Where the parent's inbox holds a submission of the report; `S` is the
/// handle the report phase waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fate<S> {
    Queued(S),
    Withdrawn,
    Placed,
    /// The parent read the report itself (`rlm.collect`, `rlm.answer`):
    /// a queued submission was withdrawn for the read, or none was made.
    Read,
}

impl<S> Fate<S> {
    /// The fate of `submission` in `state`: placed once it has a
    /// transcript entry, withdrawn once it settled without one.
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

/// The report phase's next move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReportStep<S> {
    /// Submit the report under this ordinal (a known request id finds its
    /// submission).
    Submit(u32),
    /// Wait for the queued submission to settle.
    Wait(S),
    /// The inbox withdrew it: the checkpoint counts this many withdrawn,
    /// and the next invocation submits it again under the next ordinal.
    Again(u32),
    /// It reached the parent's transcript: the task ends.
    Done,
}

/// The ordinal of the next submission of a report the parent's inbox
/// withdrew `withdrawn` submissions of.
fn report_ordinal(withdrawn: u32) -> u32 {
    FIRST_REPORT_ORDINAL + withdrawn
}

/// The count of withdrawn submissions of a report whose next submission
/// goes under `ordinal` (a reply of the compiled core).
fn withdrawn_of(ordinal: u64) -> SessionResult<u32> {
    u32::try_from(ordinal)
        .ok()
        .and_then(|ordinal| ordinal.checked_sub(FIRST_REPORT_ORDINAL))
        .ok_or_else(|| SessionError::error(format!("a report ordinal out of range: {ordinal}")))
}

/// The one report rule (`owe.next` in `bend/child.bend`, run by the
/// compiled Bend core; `child_ffi_answers`): the move of the report phase
/// whose report had `withdrawn` submissions withdrawn, when its current
/// submission has `fate` (`None`: not submitted). It submits again only
/// once it saw its submission withdrawn, so at most one submission of the
/// report is ever live (`child_one_live`).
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
                // `tag_of` answers a tag below 4: this is 3.
                _ => Ok(ReportStep::Done),
            })
        },
    )
}

/// The report an abort of the task at `checkpoint` hands on (`cut.ph` in
/// `bend/child.bend`, run by the compiled Bend core; `child_ffi_answers`):
/// the report phase's, under its request ids, or the cancelled report a
/// delete of the running child `row` owes.
fn owed_on_abort(
    checkpoint: &ChildCheckpoint,
    child: TaskId,
    row: &ChildRow,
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
                // The abort reads no clock: the watch phase goes as an empty one.
                request.tag(0).none().nat(0).nat(0);
            }
            // A delete of a child that has not ended owes the cancelled report.
            request.bool(row.delete_requested() && !row.status.is_terminal());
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
                // `tag_of` answers a tag below 3: this is 2.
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

/// Define the child task over `services`.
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
                Ok(match (&input.owed, input.child) {
                    (Some(owed), _) => ChildCheckpoint::Report {
                        report: owed.report.clone(),
                        withdrawn: owed.withdrawn,
                    },
                    (None, Some(_)) => ChildCheckpoint::Prompt,
                    (None, None) => ChildCheckpoint::Spawn,
                })
            },
            phase(services, abort),
        )
        // Version 1 stored a report as its text only: the watch derives the
        // report again from the settled child, and the request id keeps a
        // report already submitted from queueing twice.
        .migrate(|input, checkpoint, _version| {
            let checkpoint = match checkpoint.get("phase").and_then(JsonValue::as_str) {
                Some("report") => fresh_watch(0, 0.0),
                Some(_) | None => from_json(checkpoint)?,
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

/// The error of a task whose checkpoint names another phase than the one
/// running: a corrupted task, never one the definition starts.
fn phase_mismatch(phase: &str) -> SessionError {
    SessionError::error(format!("RLM child {phase} phase without its checkpoint"))
}

/// A watch or delivery wait yields to an abort mark or a closing Harness.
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
        if let Err(error) = self.host.cancel(request).await {
            runtime.report(SessionError::error(format!(
                "RLM child {task_id} cancel{context}: {error:#}"
            )))?;
        }
        Ok(())
    }
}

/// The child task whose work `task` serves: its own, or, for a task
/// carrying an aborted child task's report, that task's. Its id names the
/// report's request ids and the host requests' idempotency keys.
fn report_task_id(task: &Running) -> TaskId {
    task.input
        .owed
        .as_ref()
        .map_or_else(|| task.id.erase(), |owed| TaskId::from_number(owed.child))
}

/// The spawn task of the child `task` serves: its registry row is keyed by
/// it and the child's identity derives from it.
fn row_task_id(task: &Running) -> TaskId {
    task.input
        .child
        .map_or_else(|| report_task_id(task), TaskId::from_number)
}

/// The child `task` serves: its registry row's key and its host identity,
/// both derived from the spawn task. The spawn phase runs on the spawn
/// task itself, so the row there is the task's own id.
fn served_child(services: &ChildrenServices, task: &Running) -> (TaskId, RlmChildIdentity) {
    let row_id = row_task_id(task);
    (row_id, child_identity(&services.parent_session_id, row_id))
}

async fn require_row(runtime: &Runtime, task: &Running, cx: &Context) -> SessionResult<ChildRow> {
    let task_id = row_task_id(task);
    read_children(runtime, task.conversation_id, cx)
        .await?
        .children
        .swap_remove(&task_id.to_string())
        .ok_or_else(|| missing_row(task_id))
}

/// `spawn`: create the child session under the task's identity. A failed
/// admission removes the row (no child exists) and fails the task with the
/// host's error, which the `rlm.spawn` caller receives.
async fn spawn(
    services: Arc<ChildrenServices>,
    task: Running,
    runtime: Runtime,
    cx: Context,
) -> SessionResult<()> {
    let row = require_row(&runtime, &task, &cx).await?;
    // Exactly once (spec O1, O7): the task and its row are the intent; the
    // host dedupes a repeat of the spawn on its idempotency key and the
    // child's identity, so a spawn a restart repeats creates one child.
    kill_point("spawn", "intended");
    let task_id = task.id.erase();
    let request = RlmChildSpawnRequest {
        idempotency_key: host_key(task_id, "spawn"),
        child: child_identity(&services.parent_session_id, task_id),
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
    // No child exists after a failed spawn: the allotment carved for it at
    // admission returns whole.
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
                            row.status = ChildStatus::Running;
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
                        tx_settle(&tx, conversation_id, tree.as_ref(), None, &End::Cancelled)
                            .await?;
                        Ok(Some(Next::Terminal {
                            outcome: TaskOutcome::Failed {
                                error: TaskOutcomeError {
                                    message: format!("{error:#}"),
                                    detail: None,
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

/// Record the end of the child of `tree` in the session's local crown:
/// what `usage` says it spent, then `end`. A child outside the session's
/// crown (main's root, a node of a crown its spawner keeps) records
/// nothing.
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

/// `prompt`: admit the task prompt (one retry, as the old route did). A
/// prompt that cannot be admitted cancels the child and reports the
/// failure. The prompt goes out while the spawning tool call may still
/// run: a cell that spawns and then waits on the child (`rlm.collect`
/// with a timeout) must see it run.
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
        let entry = runtime
            .entry(EntryId::from_number(*id), &cx)
            .await?
            .ok_or_else(|| {
                SessionError::error(format!("The hand-over's user entry {id} is gone"))
            })?;
        images.extend(super::worker::entry_images(&entry));
    }
    let request = RlmChildPromptRequest {
        idempotency_key: host_key(task_id, "prompt"),
        session_id: identity.session_id.clone(),
        rlm_child_id: identity.rlm_child_id.clone(),
        prompt: task_text(&task.input.prompt, &task.input.items),
        kind: task.input.kind,
        row_id: match task.input.child {
            None => format!("spawn:{}", identity.rlm_child_id),
            Some(_) => format!("task:{task_id}"),
        },
        details: task.input.details,
        images,
    };
    // The child of a spawn draws from this session's account, or holds the
    // allotment its admission carved. A child that gave its budget back
    // when its last task ended (a re-task) joins the account again first;
    // without that the prompt is not sent.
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
        // The child got no task: its budget goes back.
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
                    row.status = ChildStatus::Error;
                    row.error = Some(error.clone());
                    row.failure = Some(ChildFailure::Undelivered);
                    // A silent child's end goes to its caller through its
                    // row, never to the inbox.
                    row.settled = report == ReportMode::Silent;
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
                Ok(Some(match report {
                    ReportMode::Inbox => report_next(ChildReport::Failed {
                        session_name: row.session_name,
                        failure: Some(ChildFailure::Undelivered),
                        error,
                        handback: None,
                        acceptance: None,
                    }),
                    ReportMode::Silent => completed(row.status),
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

fn report_next(report: ChildReport) -> Next {
    NextTaskState::Running {
        checkpoint: ChildCheckpoint::Report {
            report,
            withdrawn: 0,
        },
    }
}

/// What one poll of the watch read, with what a report of it needs.
enum Seen {
    /// The child is unsettled (running, or idle with background jobs).
    Unsettled,
    /// The poll got no answer.
    Unreached { error: anyhow::Error },
    /// The child's run failed.
    Failed {
        failure: ChildFailure,
        error: String,
        acceptance: Option<RlmChildVerdict>,
    },
    /// The child's run answered; `work`: the hand-back of its work list.
    Answered {
        answer_preview: Option<String>,
        acceptance: Option<RlmChildVerdict>,
        work: HandBack,
    },
}

/// The task's next state after the watch's poll `poll`, which ended at
/// `now`, read `seen` and got `call` (`verdict` in `bend/child.bend`):
/// watch on, report, or end; `row` takes the child's end and the verdict
/// of its acceptance. A child that answered through an agent message, and
/// every child of a silent task, owes no notice.
fn watched_next(
    call: Call,
    seen: Seen,
    poll: u64,
    now: f64,
    row: &mut ChildRow,
    stall: std::time::Duration,
) -> SessionResult<Next> {
    let (why, reports) = match call {
        // Each failed poll in a row doubles the pause.
        Call::Watches(vigil) => {
            return Ok(NextTaskState::Running {
                checkpoint: ChildCheckpoint::Watch {
                    poll: poll + 1,
                    next_poll_at: now
                        + WATCH_POLL_INTERVAL_MS * 2_f64.powf(f64::from(vigil.failures)),
                    vigil,
                },
            })
        }
        Call::Reports(report) => (Some(report), true),
        Call::Settles(why) => (why, false),
    };
    let report = match (seen, why) {
        (Seen::Answered { answer_preview, acceptance, work }, None | Some(Report::Completed)) => {
            row.answer_preview.clone_from(&answer_preview);
            if acceptance.is_some() {
                row.acceptance.clone_from(&acceptance);
            }
            match work {
                HandBack::Finished => {
                    row.status = ChildStatus::Done;
                    ChildReport::CompletedWithoutReply {
                        session_name: row.session_name.clone(),
                        last_assistant_text_preview: answer_preview,
                        handback: row.handback.clone(),
                        acceptance,
                    }
                }
                HandBack::Stopped(stopped) => {
                    row.status = ChildStatus::Stopped;
                    row.stopped = Some(stopped.clone());
                    ChildReport::Stopped {
                        session_name: row.session_name.clone(),
                        stopped,
                        last_assistant_text_preview: answer_preview,
                        handback: row.handback.clone(),
                        acceptance,
                    }
                }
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
        row.settled = true;
        completed(row.status)
    })
}

/// The row of a child the watch ends as failed with `failure`, and the
/// report of it; `acceptance` is the verdict on the child's final state
/// its harness read, when it read one.
fn watch_failed(
    row: &mut ChildRow,
    failure: ChildFailure,
    error: String,
    acceptance: Option<RlmChildVerdict>,
) -> ChildReport {
    row.status = ChildStatus::Error;
    row.error = Some(error.clone());
    row.failure = Some(failure);
    if acceptance.is_some() {
        row.acceptance.clone_from(&acceptance);
    }
    ChildReport::Failed {
        session_name: row.session_name.clone(),
        failure: Some(failure),
        error,
        handback: row.handback.clone(),
        acceptance,
    }
}

/// `watch`: one long-poll per invocation. Every poll commits progress (the
/// attributed usage, the watch's clock, the next deadline), so a restarted
/// parent resumes the watch where it stopped and never bills a child
/// twice. The clock counts the time of this invocation only: a parent's
/// own downtime is not the child's. The pause before a re-poll is the
/// polling session's: a reopened parent's first poll runs at once.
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
    // Only a poll tells a reopened (restarted) parent whether the child's
    // run was interrupted while it was down (H5), so its first poll does
    // not wait out a pause the closed session scheduled: after a poll the
    // daemon's own shutdown failed, that was 4 s (up to 32 s), and the
    // restarted roster read the interrupted child as `running` meanwhile.
    let first_poll = services
        .polled
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(task_id.get());
    if !first_poll {
        runtime.sleep(next_poll_at, &cx).await?;
    }
    let (row_id, identity) = served_child(&services, &task);
    // The long poll yields to an abort mark or a closing Harness: the
    // invocation is joined before the abort handler runs.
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
    // A paused child starts nothing, so it owes no progress: the time of a
    // wait that saw it paused is not the stall clock's.
    let elapsed = if observed
        .as_ref()
        .is_ok_and(|observation| observation.paused)
    {
        0.0
    } else {
        (now - started).max(0.0)
    };
    let call = move |obs| verdict(vigil, stall.as_secs_f64() * 1000.0, elapsed, obs, report);
    // An answer's call reads whether the child replied to its parent, on
    // the row the commit holds; every other call is made here, before the
    // watch acts on it.
    let (usage, progress, answer, seen, called) = match observed {
        Ok(RlmChildObservation {
            state,
            usage,
            progress,
            answer,
            paused: _,
            acceptance,
            items,
        }) => {
            let (seen, called) = match state {
                RlmChildRunState::Running | RlmChildRunState::Idle { .. } => {
                    (Seen::Unsettled, Some(call(Obs::Busy { progress })))
                }
                RlmChildRunState::Answered { answer_preview } => (
                    Seen::Answered {
                        answer_preview,
                        acceptance,
                        work: HandBack::of(&task.input.items, items.as_ref()),
                    },
                    None,
                ),
                RlmChildRunState::Failed { failure, error } => (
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
        // Abort its run, then stop its agent, so its worker is released.
        // Each may take its full host timeout: an abort mark ends the wait
        // (the abort handler cancels the child itself).
        let request = |verb| cancel_request(task_id, &identity.session_id, verb);
        let cancelled = interruptible(&signal, services.host.cancel(request("cancel"))).await?;
        let stopped = interruptible(&signal, services.host.stop(request("stop"))).await?;
        for (verb, outcome) in [("cancel", cancelled), ("stop", stopped)] {
            if let Err(error) = outcome {
                runtime.report(SessionError::error(format!(
                    "RLM child {task_id} {verb} after the watch gave up on it: {error:#}"
                )))?;
            }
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
    // A failed split child runs again once, from its partial work, when
    // the core admits the redo (T11). Record its failure and partial patch,
    // then grant the child's limit again. A refusal or undelivered redo
    // prompt leaves the failure to be reported.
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
            let Some(local) =
                tree::read_local(&runtime.hook_api(), task.conversation_id, &cx).await?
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
            let dir = (*dir).into();
            let extra = match local.crown().tree.at(&[dir]).map(|node| node.info().limit) {
                Some(eukhe_bend::rules::agent_tree::Lim::Value(limit)) => limit,
                Some(eukhe_bend::rules::agent_tree::Lim::Unlimited) | None => 0,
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
    let (handback, patch) = if ending {
        // The child ended: its budget goes back to this session's
        // account (an allotment's spend becomes this session's, a shared
        // member leaves the account), before the commit that ends the
        // watch (a rerun gives back nothing twice; after a failure the
        // next open asks again).
        services.release(&runtime, &identity.session_id).await?;
        // A writer that finished hands its scope's writes back at once,
        // then its checks run (which may wait long for a slot); one that
        // failed keeps its partial work in its workspace (applied only
        // when the parent absorbs it), and its run is cancelled so its own
        // subtree is too.
        let writer = tree_spawn
            .filter(|spawn| spawn.workspace() == WorkspaceMode::Isolated)
            .map(|spawn| spawn.handback(&identity.session_id, &identity.rlm_child_id));
        match (writer, answered) {
            (None, _) => (None, None),
            (Some(request), true) => {
                let mut integrated =
                    interruptible(&signal, hand_back(services.host.as_ref(), request.clone()))
                        .await?;
                if let Some(HandbackOutcome::Done { handback }) = &mut integrated {
                    // Commit the integration before checks run: the parent's
                    // status shows the work from its arrival, and an abort
                    // during the checks keeps a stopped child stopped.
                    let outcome = HandbackOutcome::Done {
                        handback: handback.clone(),
                    };
                    let stopped = stopped.cloned();
                    commit_row(&runtime, task.conversation_id, row_id, &cx, move |row| {
                        row.handback = Some(outcome);
                        row.stopped = stopped;
                    })
                    .await?;
                    let request = RlmChildCheckRequest {
                        handback: request,
                        progress: services.checks.clone(),
                    };
                    let checks =
                        interruptible(&signal, check(services.host.as_ref(), request)).await?;
                    handback.child_check = checks.child_check;
                    handback.parent_check = checks.parent_check;
                }
                (integrated, None)
            }
            (Some(request), false) => {
                let patch =
                    interruptible(&signal, measure(services.host.as_ref(), request)).await?;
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
        }
    } else {
        (None, None)
    };
    let tree_spawn = task.input.tree;
    let recorder = services.semantic_edges.clone();
    let finished = stopped.is_none();
    let conversation_id = task.conversation_id;
    let tick_now = whole_ms(super::requests::now_ms());
    let late = Arc::new(Mutex::new(Vec::new()));
    let late_tasks = Arc::clone(&late);
    runtime
        .commit(
            move |tx, _current| async move {
                let mut row = tx_row(&tx, conversation_id, row_id, task_id).await?;
                // A settled child's return is claimed on the parent's ledger BEFORE
                // the commit that delivers its notice (TS records the return before
                // the notice triggers the parent's next turn): the child's last
                // committed request, read from its ledger in its RLM session dir; a
                // child with no ledger returns nothing (an absent edge beats a wrong
                // one).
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
                    // The child runs again: its watch starts over.
                    tree::tx_put_local(&tx, conversation_id, &local).await?;
                    super::registry::tx_put_row(&tx, conversation_id, &row).await?;
                    return Ok(Some(NextTaskState::Running {
                        checkpoint: fresh_watch(poll + 1, now),
                    }));
                }
                if ending {
                    let end = if answered {
                        let integrated = handback.as_ref().and_then(HandbackOutcome::integrated);
                        End::Finished(
                            integrated
                                .map_or_else(Vec::new, |result| result.handback.patch.clone()),
                        )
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
                if report == ReportMode::Silent && answered {
                    row.answer = answer;
                }
                // A reply with items left is no hand-back: the parent gets the stopped report.
                let called = called.unwrap_or_else(|| {
                    call(Obs::Answered {
                        replied: finished && row.replied_since_task,
                    })
                });
                let next = watched_next(called, seen, poll, now, &mut row, stall)?;
                super::registry::tx_put_row(&tx, conversation_id, &row).await?;
                Ok(Some(next))
            },
            &cx,
        )
        .await?;
    // A tick cancelled the children past their deadline (and those under
    // them): their tasks abort.
    let late = std::mem::take(&mut *late.lock().unwrap_or_else(PoisonError::into_inner));
    if let Some(harness) = services.harness.get() {
        for id in late {
            harness.abort_task(TaskId::from_number(id), &cx).await?;
        }
    }
    Ok(())
}

/// Hand an ended writer's workspace back into the parent's by its
/// scope, its checks still to run; `None` for a child in the shared
/// workspace.
#[tracing::instrument(skip(host))]
async fn hand_back(
    host: &dyn RlmSubagentHost,
    request: RlmChildHandbackRequest,
) -> Option<HandbackOutcome> {
    match host.hand_back(request).await {
        Ok(Some(handback)) => Some(HandbackOutcome::Done {
            handback: Box::new(RlmChildHandback {
                handback,
                child_check: CheckRun::Pending,
                parent_check: CheckRun::Pending,
            }),
        }),
        Ok(None) => None,
        Err(error) => Some(HandbackOutcome::Failed {
            error: format!("{error:#}"),
        }),
    }
}

/// Publish an intermediate result without advancing the task phase.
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

/// The checks of an integrated writer; checks the host could not run
/// say why.
#[tracing::instrument(skip_all)]
async fn check(host: &dyn RlmSubagentHost, request: RlmChildCheckRequest) -> HandbackChecks {
    match host.check(request).await {
        Ok(Some(checks)) => checks,
        Ok(None) => HandbackChecks {
            child_check: CheckRun::None,
            parent_check: CheckRun::None,
        },
        Err(error) => {
            let error = format!("{error:#}");
            HandbackChecks {
                child_check: CheckRun::NotRun {
                    error: error.clone(),
                },
                parent_check: CheckRun::NotRun { error },
            }
        }
    }
}

/// The patch of a writer that did not finish, taking nothing back; empty
/// when it cannot be read (the workspace keeps the work either way).
#[tracing::instrument(skip(host))]
async fn measure(host: &dyn RlmSubagentHost, request: RlmChildHandbackRequest) -> Patch {
    match host.measure(request).await {
        Ok(patch) => patch.unwrap_or_default(),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "measuring a child's partial patch");
            Vec::new()
        }
    }
}

/// `report`: deliver the owed report, then end the task. The child is
/// settled once its report is admitted, but the report stays owed until
/// it reaches the parent's transcript: a queued input the parent's inbox
/// withdraws (a conversation abort) settles unanswered without an entry,
/// and the report is submitted again under the next request id once the
/// aborted run is over (an input queued behind a run that ends by abort
/// waits for the next run). When the abort is a close's (a daemon
/// shutdown, a session switch), the closing parent admits no submission
/// and the reopened session delivers the report. A report the parent
/// read itself (the row's `read`, set by `rlm.collect` / `rlm.answer`)
/// reached it: a queued submission is withdrawn and none is made.
async fn report(
    services: Arc<ChildrenServices>,
    task: Running,
    runtime: Runtime,
    cx: Context,
) -> SessionResult<()> {
    let (conversation_id, task_id) = (task.conversation_id, row_task_id(&task));
    let report_id = report_task_id(&task);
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
    // The waits yield to an abort mark or a closing Harness; a rerun finds
    // the same submission by its request id.
    let signal = runtime.signal();
    let mut fate: Option<Fate<Arc<dyn Submission>>> = None;
    let again = loop {
        // Read before each move: a read committed after the last look (it
        // may have raced the submission, before the row named it) is seen
        // here. The read report's fate (`Fate.read` in `bend/child.bend`):
        // a queued submission is withdrawn for the read, one already placed
        // stays placed (the read lost the race), any other is read.
        let read = read_children(&runtime.hook_api(), conversation_id, &cx)
            .await?
            .children
            .get(&task_id.to_string())
            .is_some_and(|row| row.read);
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
                if withdrawn > 0 {
                    let conversation = owner().await?;
                    interruptible(&signal, conversation.wait_for_idle(&cx)).await??;
                }
                // Submit under this ordinal: a replay between submission and commit
                // finds the same request instead of queueing a second report. A
                // closing parent aborts its run and withdraws queued inputs first;
                // admitting a report then would start another run on it. Wait for
                // close to end this invocation; the reopened session delivers it.
                let conversation = owner().await?;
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
                    row.settled = true;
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
    runtime
        .commit(
            move |tx, _current| async move {
                if let Some(withdrawn) = again {
                    return Ok(Some(NextTaskState::Running {
                        checkpoint: ChildCheckpoint::Report { report, withdrawn },
                    }));
                }
                // A report read before its first submission settles the
                // child here.
                let row = tx_update_row(&tx, conversation_id, task_id, |row| {
                    row.settled = true;
                    row.report_submission = None;
                })
                .await?;
                Ok(Some(completed(row.status)))
            },
            &cx,
        )
        .await
}

/// Abort: a delete (the row's `deletion`) owes the cancelled notice;
/// a plain cancel suppresses the no-reply notice (TS
/// `run.suppressTerminalNotice`). A child whose prompt may have been
/// admitted is cancelled at the host; a delete tears it down itself.
///
/// An owed report (the report phase's, or a delete's) is handed to a new
/// task that starts in the report phase under the same request ids: the
/// one report rule (submit, wait for placement, submit again under the
/// next id after each withdrawal) then delivers it, also when the abort
/// that reached this task withdrew it. The abort that reached this task
/// does not reach the new one (`bend/child.bend`, `cut.ph`).
async fn abort(
    services: Arc<ChildrenServices>,
    task: Running,
    runtime: Runtime,
    cx: Context,
) -> SessionResult<()> {
    let row = require_row(&runtime, &task, &cx).await?;
    let task_id = report_task_id(&task);
    let row_id = row_task_id(&task);
    let running = !row.status.is_terminal();
    let prompt_admissible = !matches!(task.checkpoint, ChildCheckpoint::Spawn);
    let deleted = row.delete_requested();
    if running && prompt_admissible && !deleted {
        services
            .cancel(&runtime, task_id, &row.session_id, "")
            .await?;
    }
    // The abort ends the run of the child this task served (a task in its
    // report phase serves none: its child ended, and may hold the budget
    // of a later task): its budget goes back.
    if !matches!(task.checkpoint, ChildCheckpoint::Report { .. }) {
        services.release(&runtime, &row.session_id).await?;
    }
    // A cancelled writer keeps its partial work in its workspace (applied
    // only when the parent absorbs it): its patch is measured, nothing is
    // taken back. A writer the abort met after its integration, while its
    // checks ran, finished: its work landed. Its checks did not run, and
    // its checkout closes.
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
            if let Err(error) = services.host.close(request).await {
                runtime.report(SessionError::error(format!(
                    "RLM child {task_id} checkout close: {error:#}"
                )))?;
            }
            None
        }
        (None, _) | (Some(_), None) => None,
    };
    let end = match &integrated {
        Some(handback) => End::Finished(handback.handback.patch.clone()),
        None => End::Cancelled,
    };
    let owed = match task.input.report {
        ReportMode::Inbox => owed_on_abort(&task.checkpoint, task_id, &row)?,
        ReportMode::Silent => None,
    };
    let mut input = task.input;
    let reporter = if let Some(owed) = owed {
        let definition = runtime
            .registry()
            .task(CHILD_TASK_KIND)
            .map(AnyTask::as_definition_ref)
            .ok_or_else(|| SessionError::error(format!("{CHILD_TASK_KIND} is not defined")))?;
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
                let row = tx_update_row(&tx, conversation_id, row_id, |row| {
                    match integrated {
                        Some(handback) => {
                            row.status = match row.stopped {
                                Some(_) => ChildStatus::Stopped,
                                None => ChildStatus::Done,
                            };
                            row.handback = Some(HandbackOutcome::Done {
                                handback: Box::new(handback),
                            });
                        }
                        None => {
                            if !row.status.is_terminal() {
                                row.status = ChildStatus::Cancelled;
                                row.error = Some(reason.to_owned());
                            }
                        }
                    }
                    if patch.is_some() {
                        row.patch = patch;
                    }
                    match reporter {
                        // The new task settles the row once it admits the
                        // report.
                        Some(reporter) => {
                            row.reporter = Some(reporter.get());
                            row.settled = false;
                        }
                        None => row.settled = true,
                    }
                })
                .await?;
                Ok(Some(NextTaskState::Terminal {
                    outcome: TaskOutcome::Aborted {
                        reason: Some(reason.to_owned()),
                        result: Some(row.status),
                    },
                }))
            },
            &cx,
        )
        .await
}

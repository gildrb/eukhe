//! The `eukhe.workflow.runs` conversation document: one record per run
//! (keyed by the task id of its `eukhe.workflow.run` task), with the run's
//! meta, its limits, its agent rows by ordinal, its phases, its log tail,
//! and whether its report was admitted. The `/workflows` view reads it
//! through [`snapshots`].

use std::collections::BTreeMap;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json, JsonObject, JsonValue};
use eukhe_durable::documents::{ConversationDoc, DocDefinition};
use eukhe_durable::session::{SessionError, SessionResult, Tx};
use eukhe_durable::types::{ConversationId, DocumentReader, DocumentReaderExt, LatestFork, TaskId};
use eukhe_types::pi_ai::IndexMap;
use eukhe_types::workflow::{
    WorkflowAgent, WorkflowAgentStatus, WorkflowPhase, WorkflowPhaseState, WorkflowRunSnapshot,
    WorkflowRunState, WorkflowSize, WORKFLOW_LOG_TAIL,
};
use serde::{Deserialize, Serialize};

use super::meta::WorkflowMeta;
use super::tree::lend_key;

/// Runs of one conversation, keyed by the run task's id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct WorkflowRuns {
    pub(crate) runs: IndexMap<String, RunRecord>,
}

/// One agent of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentRow {
    pub(crate) ordinal: u32,
    pub(crate) label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) phase: Option<String>,
    pub(crate) status: WorkflowAgentStatus,
    /// The resume key: the hash of the prompt and options, and the
    /// occurrence of that pair in the run.
    pub(crate) key: String,
    /// The child's session name (`wf<run>-<ordinal>`); `None` for a cached
    /// agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) child_name: Option<String>,
    /// The session names of the children that answered again after a
    /// schema mismatch (`wf<run>-<ordinal>r`), in spawn order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) retries: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) child_session_id: Option<String>,
    /// What the agent returned to the script (a string, an object, or
    /// `null`), once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) note: Option<String>,
    /// Whether the agent counts against the run's `max_agents`.
    pub(crate) counted: bool,
    /// The writing batch that holds the agent (the batch's key); `None`:
    /// a read-only agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) batch: Option<u32>,
}

impl AgentRow {
    fn reusable(&self) -> bool {
        matches!(
            self.status,
            WorkflowAgentStatus::Done | WorkflowAgentStatus::Cached
        )
    }

    /// The session names of every child the agent spawned: its own, then
    /// its retries.
    pub(crate) fn child_names(&self) -> impl Iterator<Item = &str> {
        self.child_name
            .iter()
            .chain(&self.retries)
            .map(String::as_str)
    }
}

/// One run: one background `eukhe.workflow.run` task, whose task id keys
/// the record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunRecord {
    pub(crate) meta: WorkflowMeta,
    pub(crate) size: WorkflowSize,
    pub(crate) concurrency: u32,
    pub(crate) max_agents: u32,
    pub(crate) state: WorkflowRunState,
    /// Wall clock at the run's start (ms).
    pub(crate) started_at: f64,
    /// The earlier run whose finished agents this run reuses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) resume_from: Option<String>,
    /// The phase the script entered last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) active_phase: Option<String>,
    /// Agents by ordinal.
    pub(crate) agents: BTreeMap<u32, AgentRow>,
    pub(crate) logs: Vec<String>,
    /// Why parts of the run gave the script `null` or threw, one line
    /// each, the first [`PROBLEM_LINES`] distinct ones: failed agents,
    /// refusals and errors `parallel()` and `pipeline()` caught. The
    /// report carries them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) problems: Vec<String>,
    /// Problems past the first [`PROBLEM_LINES`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) more_problems: u32,
    /// The task id of the `workflow` tool call that started the run: a
    /// rerun of that call finds the run instead of starting another.
    #[serde(default)]
    pub(crate) call_task: String,
    /// Whether the run's report to the conversation was admitted. A run
    /// is busy work of its conversation until then. A record written
    /// before runs ran in the background owes no report: settled.
    #[serde(default = "settled_before_background_runs")]
    pub(crate) settled: bool,
    /// The task that carries the report on after an abort of the run's
    /// task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reporter: Option<u64>,
    /// Counts the changes of the run: its progress token.
    #[serde(default)]
    pub(crate) revision: u64,
}

fn settled_before_background_runs() -> bool {
    true
}

/// The problems a record keeps (and its report lists) by line.
const PROBLEM_LINES: usize = 20;

// serde's `skip_serializing_if` passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(count: &u32) -> bool {
    *count == 0
}

impl RunRecord {
    /// Keep a terminal state already committed by a concurrent cancellation.
    pub(super) fn finish(&mut self, state: WorkflowRunState) {
        if !self.state.is_terminal() {
            self.state = state;
        }
        if self.state != WorkflowRunState::Done {
            self.cancel_live_agents();
        }
    }

    /// A new running record.
    pub(crate) fn start(
        meta: WorkflowMeta,
        size: WorkflowSize,
        limits: eukhe_types::workflow::WorkflowLimits,
        started_at: f64,
        resume_from: Option<String>,
        call_task: String,
    ) -> Self {
        Self {
            meta,
            size,
            concurrency: limits.concurrency,
            max_agents: limits.max_agents,
            state: WorkflowRunState::Running,
            started_at,
            resume_from,
            active_phase: None,
            agents: BTreeMap::new(),
            logs: Vec::new(),
            problems: Vec::new(),
            more_problems: 0,
            call_task,
            settled: false,
            reporter: None,
            revision: 0,
        }
    }

    /// The task that owes the run's report: the reporter after an abort,
    /// else the run's own task (`run_id`).
    ///
    /// # Errors
    ///
    /// `run_id` is not a task id.
    pub(crate) fn report_task(&self, run_id: &str) -> SessionResult<TaskId> {
        self.reporter
            .map_or_else(|| run_task_id(run_id), |id| Ok(TaskId::from_number(id)))
    }

    /// Mark every agent that did not end cancelled.
    pub(crate) fn cancel_live_agents(&mut self) {
        for agent in self.agents.values_mut() {
            if !agent.status.is_terminal() {
                agent.status = WorkflowAgentStatus::Cancelled;
            }
        }
    }

    /// The keys of the run's writing batches (`batch_doc`), in order.
    pub(crate) fn batch_keys(&self, run_id: &str) -> Vec<String> {
        let mut firsts: Vec<u32> = self
            .agents
            .values()
            .filter_map(|agent| agent.batch)
            .collect();
        firsts.sort_unstable();
        firsts.dedup();
        firsts
            .into_iter()
            .map(|first| lend_key(run_id, first))
            .collect()
    }

    /// The answers of the agents that finished, one `label: answer` line
    /// each in ordinal order: what a cancelled run still gives back.
    pub(crate) fn finished_answers(&self) -> String {
        self.agents
            .values()
            .filter(|agent| agent.reusable())
            .filter_map(|agent| {
                agent
                    .result
                    .as_ref()
                    .map(|answer| format!("{}: {}", agent.label, answer_text(answer)))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Agents that count against `max_agents`.
    pub(crate) fn spawned(&self) -> u32 {
        let counted = self.agents.values().filter(|agent| agent.counted).count();
        u32::try_from(counted).unwrap_or(u32::MAX)
    }

    /// Keep the last [`WORKFLOW_LOG_TAIL`] lines with `line` appended.
    pub(crate) fn push_log(&mut self, line: String) {
        self.logs.push(line);
        let excess = self.logs.len().saturating_sub(WORKFLOW_LOG_TAIL);
        self.logs.drain(..excess);
    }

    /// Record the problem `line`: in the log, and once in the problems.
    pub(crate) fn push_problem(&mut self, line: String) {
        self.push_log(line.clone());
        if self.problems.contains(&line) {
            return;
        }
        if self.problems.len() < PROBLEM_LINES {
            self.problems.push(line);
        } else {
            self.more_problems = self.more_problems.saturating_add(1);
        }
    }

    /// The report's problems section: a heading, then one line per
    /// problem; empty without problems.
    pub(crate) fn problem_report(&self) -> String {
        if self.problems.is_empty() {
            return String::new();
        }
        let mut text = String::from("Problems (why results are null):");
        for line in &self.problems {
            text.push_str("\n- ");
            text.push_str(line);
        }
        if self.more_problems > 0 {
            text.push_str("\n- ");
            text.push_str(&self.more_problems.to_string());
            text.push_str(" more (see /workflows)");
        }
        text
    }

    /// The agents whose answers a run resuming this one reuses.
    pub(crate) fn reusable(&self) -> usize {
        self.agents
            .values()
            .filter(|agent| agent.reusable())
            .count()
    }

    /// The view of the run.
    pub(crate) fn snapshot(&self, run_id: &str, session_id: &str) -> WorkflowRunSnapshot {
        let active = self.active_phase.as_deref();
        let active_index = active.and_then(|title| {
            self.meta
                .phases
                .iter()
                .position(|phase| phase.as_str() == title)
        });
        let terminal = self.state.is_terminal();
        let phases = self
            .meta
            .phases
            .iter()
            .enumerate()
            .map(|(index, title)| WorkflowPhase {
                title: title.clone(),
                state: match active_index {
                    Some(active) if index < active => WorkflowPhaseState::Done,
                    Some(active) if index > active => WorkflowPhaseState::Pending,
                    Some(_) | None if terminal => WorkflowPhaseState::Done,
                    Some(_) => WorkflowPhaseState::Active,
                    None => WorkflowPhaseState::Pending,
                },
            })
            .collect();
        let failed = self
            .agents
            .values()
            .filter(|agent| {
                matches!(
                    agent.status,
                    WorkflowAgentStatus::Failed | WorkflowAgentStatus::Cancelled
                )
            })
            .count();
        WorkflowRunSnapshot {
            run_id: run_id.to_owned(),
            session_id: session_id.to_owned(),
            name: self.meta.name.clone(),
            description: self.meta.description.clone(),
            size: self.size,
            state: self.state.clone(),
            phases,
            agents: self
                .agents
                .values()
                .map(|agent| WorkflowAgent {
                    ordinal: agent.ordinal,
                    label: agent.label.clone(),
                    phase: agent.phase.clone(),
                    status: agent.status,
                    child_session_id: agent.child_session_id.clone(),
                    note: agent.note.clone(),
                })
                .collect(),
            spawned: self.spawned(),
            done: u32::try_from(self.reusable()).unwrap_or(u32::MAX),
            failed: u32::try_from(failed).unwrap_or(u32::MAX),
            max_agents: self.max_agents,
            concurrency: self.concurrency,
            logs: self.logs.clone(),
        }
    }
}

/// Plain text answers are shown without JSON quotes.
pub(super) fn answer_text(value: &serde_json::Value) -> std::borrow::Cow<'_, str> {
    match value {
        serde_json::Value::String(text) => std::borrow::Cow::Borrowed(text),
        other => std::borrow::Cow::Owned(other.to_string()),
    }
}

pub(crate) static WORKFLOW_RUNS_DOC: ConversationDoc<WorkflowRuns> = match ConversationDoc::define(
    DocDefinition {
        kind: "eukhe.workflow.runs",
        version: 1,
        initial: WorkflowRuns::default,
        migrate: None,
        checkpoint_when: None,
    },
    // Runs belong to the conversation that ran them; a fork starts without
    // any.
    LatestFork::Initial,
) {
    Ok(token) => token,
    Err(_) => panic!("eukhe.workflow.runs has a valid version"),
};

fn decode(value: Option<Arc<JsonObject>>) -> SessionResult<WorkflowRuns> {
    match value {
        None => Ok(WorkflowRuns::default()),
        Some(value) => Ok(from_json(&JsonValue::Object(value))?),
    }
}

/// The committed runs of `conversation_id`.
///
/// # Errors
///
/// Document read failures.
pub(crate) async fn read_runs(
    reader: &(impl DocumentReader + ?Sized),
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<WorkflowRuns> {
    decode(
        reader
            .snapshot(&WORKFLOW_RUNS_DOC, conversation_id, cx)
            .await?,
    )
}

/// The record of `run_id` inside a commit.
pub(crate) async fn tx_run(
    tx: &Tx,
    conversation_id: ConversationId,
    run_id: &str,
) -> SessionResult<Option<RunRecord>> {
    let runs = tx
        .doc(&WORKFLOW_RUNS_DOC, conversation_id)
        .await?
        .child("runs")?;
    match runs.get(run_id)? {
        None => Ok(None),
        Some(item) => Ok(Some(from_json(&item.to_value()?)?)),
    }
}

pub(super) fn no_record(run_id: &str) -> SessionError {
    SessionError::error(format!("workflow run {run_id} has no record"))
}

/// A task or global always belongs to an existing run, unlike its optional resume source.
pub(super) async fn required_run(
    tx: &Tx,
    conversation_id: ConversationId,
    run_id: &str,
) -> SessionResult<RunRecord> {
    tx_run(tx, conversation_id, run_id)
        .await?
        .ok_or_else(|| no_record(run_id))
}

/// Every run of `conversation_id` inside a commit.
pub(crate) async fn tx_runs(
    tx: &Tx,
    conversation_id: ConversationId,
) -> SessionResult<WorkflowRuns> {
    let runs = tx.doc(&WORKFLOW_RUNS_DOC, conversation_id).await?;
    Ok(from_json(&runs.value()?)?)
}

/// The run that the `workflow` call of task `call_task` started, inside a
/// commit: its id and record.
pub(crate) async fn tx_run_of_call(
    tx: &Tx,
    conversation_id: ConversationId,
    call_task: &str,
) -> SessionResult<Option<(String, RunRecord)>> {
    Ok(tx_runs(tx, conversation_id)
        .await?
        .runs
        .into_iter()
        .find(|(_, record)| record.call_task == call_task))
}

/// Write `record` as `run_id` inside a commit; the write counts as one
/// change of the run (its `revision`).
pub(crate) async fn tx_put_run(
    tx: &Tx,
    conversation_id: ConversationId,
    run_id: &str,
    record: &mut RunRecord,
) -> SessionResult<()> {
    record.revision = record.revision.wrapping_add(1);
    let runs = tx
        .doc(&WORKFLOW_RUNS_DOC, conversation_id)
        .await?
        .child("runs")?;
    runs.set(run_id.to_owned(), to_json(&*record)?)?;
    Ok(())
}

/// The task id of run `run_id`.
///
/// # Errors
///
/// `run_id` is not a task id.
pub(crate) fn run_task_id(run_id: &str) -> SessionResult<TaskId> {
    run_id
        .parse()
        .map(TaskId::from_number)
        .map_err(|_| SessionError::error(format!("workflow run id {run_id} is not a task id")))
}

/// The tasks that owe the report of an unsettled run of
/// `conversation_id`, in start order: a run is busy work of its
/// conversation until its report is admitted (the idle wait, the worker's
/// idle exit, and autonomous continuations hold for it).
///
/// # Errors
///
/// Document read failures, and a run id that is not a task id.
pub async fn unsettled_run_tasks(
    reader: &(impl DocumentReader + ?Sized),
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<Vec<TaskId>> {
    let runs = read_runs(reader, conversation_id, cx).await?;
    runs.runs
        .iter()
        .filter(|(_, record)| !record.settled)
        .map(|(run_id, record)| record.report_task(run_id))
        .collect()
}

/// The unsettled runs of one conversation, as its run outcome counts
/// them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnsettledRuns {
    /// How many runs are unsettled.
    pub count: usize,
    /// The sum (wrapping) of their revisions: it changes when any of them
    /// changes.
    pub progress: u64,
}

/// The unsettled runs of `conversation_id`: how many, and their progress.
///
/// # Errors
///
/// Document read failures.
pub async fn unsettled_runs(
    reader: &(impl DocumentReader + ?Sized),
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<UnsettledRuns> {
    let runs = read_runs(reader, conversation_id, cx).await?;
    Ok(runs.runs.values().filter(|record| !record.settled).fold(
        UnsettledRuns::default(),
        |sum, record| UnsettledRuns {
            count: sum.count + 1,
            progress: sum.progress.wrapping_add(record.revision),
        },
    ))
}

/// The runs of `conversation_id` of session `session_id`, newest first.
///
/// # Errors
///
/// Document read failures.
pub async fn snapshots(
    reader: &(impl DocumentReader + ?Sized),
    conversation_id: ConversationId,
    session_id: &str,
    cx: &Context,
) -> SessionResult<Vec<WorkflowRunSnapshot>> {
    let runs = read_runs(reader, conversation_id, cx).await?;
    let mut records: Vec<(&String, &RunRecord)> = runs.runs.iter().collect();
    records.sort_by(|(_, a), (_, b)| b.started_at.total_cmp(&a.started_at));
    Ok(records
        .into_iter()
        .map(|(run_id, record)| record.snapshot(run_id, session_id))
        .collect())
}

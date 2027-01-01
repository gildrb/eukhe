use std::collections::BTreeMap;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json};
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::session::{SessionError, SessionResult, Tx};
use eukhe_durable::types::{ConversationId, DocumentReader, LatestFork, TaskId};
use eukhe_types::pi_ai::IndexMap;
use eukhe_types::workflow::{
  WorkflowAgent, WorkflowAgentStatus, WorkflowPhase, WorkflowPhaseState, WorkflowRunSnapshot,
  WorkflowRunState, WorkflowSize, WORKFLOW_LOG_TAIL,
};
use serde::{Deserialize, Serialize};

use super::meta::WorkflowMeta;
use super::tree::batch_key;
use crate::orchestration::autonomous::read_doc;
use crate::storage::{v1_doc, Checkpoint};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct WorkflowRuns {
  pub(crate) runs: IndexMap<String, RunRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentRow {
  pub(crate) ordinal: u32,
  pub(crate) label: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) phase: Option<String>,
  pub(crate) status: WorkflowAgentStatus,
  pub(crate) key: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) child_name: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub(crate) retries: Vec<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) child_session_id: Option<String>,
  #[serde(
    default,
    deserialize_with = "result_value",
    skip_serializing_if = "Option::is_none"
  )]
  pub(crate) result: Option<serde_json::Value>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) note: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) batch: Option<u32>,
}

fn result_value<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
  D: serde::Deserializer<'de>,
{
  serde_json::Value::deserialize(deserializer).map(Some)
}

impl AgentRow {
  fn reusable(&self) -> bool {
    matches!(
      self.status,
      WorkflowAgentStatus::Done | WorkflowAgentStatus::Cached
    )
  }

  pub(crate) fn child_names(&self) -> impl Iterator<Item = &str> {
    self
      .child_name
      .iter()
      .chain(&self.retries)
      .map(String::as_str)
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunRecord {
  pub(crate) meta: WorkflowMeta,
  pub(crate) size: WorkflowSize,
  pub(crate) concurrency: u32,
  pub(crate) state: WorkflowRunState,
  pub(crate) started_at: f64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) resume_from: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) active_phase: Option<String>,
  pub(crate) agents: BTreeMap<u32, AgentRow>,
  pub(crate) logs: Vec<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub(crate) problems: Vec<String>,
  #[serde(default, skip_serializing_if = "is_zero")]
  pub(crate) more_problems: u32,
  #[serde(default)]
  pub(crate) call_task: String,
  #[serde(default = "settled_before_background_runs")]
  pub(crate) settled: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) reporter: Option<u64>,
  #[serde(default)]
  pub(crate) revision: u64,
  #[serde(default)]
  pub(crate) replay_version: u32,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub(crate) replay_store_committed: bool,
}

fn settled_before_background_runs() -> bool {
  true
}

const PROBLEM_LINES: usize = 20;

// serde's `skip_serializing_if` passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(count: &u32) -> bool {
  *count == 0
}

impl RunRecord {
  pub(super) fn has_failures(&self) -> bool {
    !self.problems.is_empty()
      || self.more_problems > 0
      || self.agents.values().any(|agent| {
        !matches!(
          agent.status,
          WorkflowAgentStatus::Done | WorkflowAgentStatus::Cached
        )
      })
  }

  pub(super) fn finish(&mut self, state: WorkflowRunState) {
    if !self.state.is_terminal() {
      self.state = if state == WorkflowRunState::Done && self.has_failures() {
        WorkflowRunState::Failed {
          error: "One or more workflow stages failed".to_owned(),
        }
      } else {
        state
      };
    }
    if self.state != WorkflowRunState::Done {
      self.cancel_live_agents();
    }
  }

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
      replay_version: super::WORKFLOW_MODULE_VERSION,
      replay_store_committed: false,
    }
  }

  /// # Errors
  pub(crate) fn report_task(&self, run_id: &str) -> SessionResult<TaskId> {
    self
      .reporter
      .map_or_else(|| run_task_id(run_id), |id| Ok(TaskId::from_number(id)))
  }

  pub(super) fn live_agent(&mut self, ordinal: u32) -> SessionResult<&mut AgentRow> {
    self
      .agents
      .get_mut(&ordinal)
      .filter(|agent| !agent.status.is_terminal())
      .ok_or_else(|| SessionError::error(format!("workflow agent {ordinal} is no longer live")))
  }

  pub(super) fn update_agent(
    &mut self,
    ordinal: u32,
    status: WorkflowAgentStatus,
    session_id: Option<String>,
  ) -> SessionResult<&mut AgentRow> {
    let agent = self.live_agent(ordinal)?;
    agent.status = status;
    agent.child_session_id = session_id;
    Ok(agent)
  }

  pub(crate) fn cancel_live_agents(&mut self) {
    for agent in self.agents.values_mut() {
      if !agent.status.is_terminal() {
        agent.status = WorkflowAgentStatus::Cancelled;
      }
    }
  }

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
      .map(|first| batch_key(run_id, first))
      .collect()
  }

  pub(crate) fn finished_answers(&self) -> String {
    self
      .agents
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

  pub(crate) fn spawned(&self) -> u32 {
    let spawned = self
      .agents
      .values()
      .filter(|agent| agent.status != WorkflowAgentStatus::Cached)
      .count();
    u32::try_from(spawned).unwrap_or(u32::MAX)
  }

  pub(crate) fn push_log(&mut self, line: String) {
    self.logs.push(line);
    let excess = self.logs.len().saturating_sub(WORKFLOW_LOG_TAIL);
    self.logs.drain(..excess);
  }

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

  pub(crate) fn reusable(&self) -> usize {
    self
      .agents
      .values()
      .filter(|agent| agent.reusable())
      .count()
  }

  pub(crate) fn snapshot(&self, run_id: &str, session_id: &str) -> WorkflowRunSnapshot {
    let active = self.active_phase.as_deref();
    let active_index = active.and_then(|title| {
      self
        .meta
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
        state: if let Some(active) = active_index {
          if index < active {
            WorkflowPhaseState::Done
          } else if index > active {
            WorkflowPhaseState::Pending
          } else if terminal {
            WorkflowPhaseState::Done
          } else {
            WorkflowPhaseState::Active
          }
        } else if terminal {
          WorkflowPhaseState::Done
        } else {
          WorkflowPhaseState::Pending
        },
      })
      .collect();
    let count = |status| {
      let n = self
        .agents
        .values()
        .filter(|agent| agent.status == status)
        .count();
      u32::try_from(n).unwrap_or(u32::MAX)
    };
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
      done: count(WorkflowAgentStatus::Done),
      failed: count(WorkflowAgentStatus::Failed),
      concurrency: self.concurrency,
      logs: self.logs.clone(),
    }
  }
}

pub(super) fn answer_text(value: &serde_json::Value) -> std::borrow::Cow<'_, str> {
  value.as_str().map_or_else(
    || std::borrow::Cow::Owned(value.to_string()),
    std::borrow::Cow::Borrowed,
  )
}

pub(crate) static WORKFLOW_RUNS_DOC: ConversationDoc<WorkflowRuns> = v1_doc(
  "eukhe.workflow.runs",
  LatestFork::Initial,
  Checkpoint::Default,
);

/// # Errors
pub(crate) async fn read_runs(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<WorkflowRuns> {
  Ok(
    read_doc(reader, &WORKFLOW_RUNS_DOC, conversation_id, cx)
      .await?
      .unwrap_or_default(),
  )
}
pub(crate) async fn tx_run(
  tx: &Tx,
  conversation_id: ConversationId,
  run_id: &str,
) -> SessionResult<Option<RunRecord>> {
  let runs = tx
    .doc(&WORKFLOW_RUNS_DOC, conversation_id)
    .await?
    .child("runs")?;
  if let Some(item) = runs.get(run_id)? {
    Ok(Some(from_json(&item.to_value()?)?))
  } else {
    Ok(None)
  }
}

pub(super) fn no_record(run_id: &str) -> SessionError {
  SessionError::error(format!("workflow run {run_id} has no record"))
}

pub(super) async fn required_run(
  tx: &Tx,
  conversation_id: ConversationId,
  run_id: &str,
) -> SessionResult<RunRecord> {
  tx_run(tx, conversation_id, run_id)
    .await?
    .ok_or_else(|| no_record(run_id))
}

pub(crate) async fn tx_runs(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<WorkflowRuns> {
  let runs = tx.doc(&WORKFLOW_RUNS_DOC, conversation_id).await?;
  Ok(from_json(&runs.value()?)?)
}

pub(crate) async fn tx_run_of_call(
  tx: &Tx,
  conversation_id: ConversationId,
  call_task: &str,
) -> SessionResult<Option<(String, RunRecord)>> {
  Ok(
    tx_runs(tx, conversation_id)
      .await?
      .runs
      .into_iter()
      .find(|(_, record)| record.call_task == call_task),
  )
}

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

/// # Errors
pub(crate) fn run_task_id(run_id: &str) -> SessionResult<TaskId> {
  run_id
    .parse()
    .map(TaskId::from_number)
    .map_err(|_| SessionError::error(format!("workflow run id {run_id} is not a task id")))
}

/// # Errors
pub async fn unsettled_run_tasks(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Vec<TaskId>> {
  let runs = read_runs(reader, conversation_id, cx).await?;
  runs
    .runs
    .iter()
    .filter(|(_, record)| !record.settled)
    .map(|(run_id, record)| record.report_task(run_id))
    .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnsettledRuns {
  pub count: usize,
  pub progress: u64,
}

/// # Errors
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

/// # Errors
pub async fn snapshots(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  session_id: &str,
  cx: &Context,
) -> SessionResult<Vec<WorkflowRunSnapshot>> {
  let runs = read_runs(reader, conversation_id, cx).await?;
  let mut records: Vec<(&String, &RunRecord)> = runs.runs.iter().collect();
  records.sort_by(|(_, a), (_, b)| b.started_at.total_cmp(&a.started_at));
  Ok(
    records
      .into_iter()
      .map(|(run_id, record)| record.snapshot(run_id, session_id))
      .collect(),
  )
}

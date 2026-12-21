//! The `wf.*` host globals behind the script API: `wf.batch` (check the
//! writing agents a script starts together as one group and start its
//! next wave as one batch on the agent tree, [`super::tree`]), `wf.agent`
//! (admit, spawn a silent child through `rlm.run`: a read-only help leaf,
//! or a writing batch's leaf; wait through `rlm.collect`, read the answer
//! through `rlm.answer`), `wf.phase`, `wf.log`, and `wf.problem` (why a
//! part of the run came back `null`). Each result is journaled by code mode, so a
//! replay never calls one twice; a global cut off by a restart runs again
//! and finds its batch, its agent row and its child by name.

use std::collections::{btree_map, HashMap};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use eukhe_bend::wire::{WireError, Writer};
use eukhe_bend::Entry;
use eukhe_chord::context::Context;
use eukhe_chord::json::JsonValue;
use eukhe_durable::codemode::CodemodeGlobal;
use eukhe_durable::harness::types::{ToolExecutionApi, ToolExecutionApiExt};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::workflow::WorkflowAgentStatus;
use futures::FutureExt;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::batch::{crown as batch_crown, place, Batch, BatchRefusal, Outcome, Wave, NEEDS_FILES};
use super::batch_doc::{tx_batches, tx_end, tx_put_batch, Batches};
use super::run_doc::{
  answer_text, no_record, required_run, tx_put_run, tx_run, tx_runs, AgentRow, RunRecord,
};
use super::schema::{extract_json, validate, SchemaMismatch};
use super::tree::{self, Facts, Written};
use crate::durable::deps::{HarnessCell, HostCall, HostRequestRegistry};
use crate::durable::rlm::{aborted, optional};

/// What the globals need from the session.
pub(super) struct WorkflowServices {
  pub(super) host_requests: HostRequestRegistry,
  pub(super) harness: HarnessCell,
}

/// What a child's spawn and wait run on: the session's host requests,
/// the calling `workflow` run, and its context.
#[derive(Clone, Copy)]
struct Host<'a> {
  services: &'a WorkflowServices,
  api: &'a Arc<dyn ToolExecutionApi>,
  cx: &'a Context,
}

/// The longest one `rlm.collect` wait asks for (the runtime caps it at 30
/// minutes); the run checks its abort between two.
const COLLECT_WAIT_MS: u64 = 30_000;
/// How `rlm.answer` refuses a name no live child holds.
const NO_SUCH_CHILD: &str = "No direct RLM child matches";
/// Characters of an answer or error a row's note keeps.
const NOTE_CHARS: usize = 160;

const AGENT_PREAMBLE: &str = "You are one agent of a dynamic workflow. Do the task below completely. Your final message is returned verbatim to the orchestrating script, so end with the full result, not a summary of your process.\n\n";
const READ_ONLY: &str =
  "You are read-only: read, run read-only commands, and report; write no file.\n\n";

/// The `wf.*` globals.
pub(super) fn globals(services: &Arc<WorkflowServices>) -> Vec<CodemodeGlobal> {
  vec![
    services_global("wf.batch", services, batch),
    services_global("wf.agent", services, agent),
    record_global("wf.phase", "title", |run, title| {
      run.push_log(format!("phase: {title}"));
      run.active_phase = Some(title);
    }),
    record_global("wf.log", "message", RunRecord::push_log),
    record_global("wf.problem", "message", RunRecord::push_problem),
  ]
}

/// A global that runs one session service: it gets this session's services
/// and the script's call, and its result is journaled like any global's.
fn services_global<F, Fut>(name: &str, services: &Arc<WorkflowServices>, run: F) -> CodemodeGlobal
where
  F: Fn(Arc<WorkflowServices>, Option<JsonValue>, Arc<dyn ToolExecutionApi>, Context) -> Fut
    + Send
    + Sync
    + 'static,
  Fut: Future<Output = SessionResult<Option<JsonValue>>> + Send + 'static,
{
  let services = Arc::clone(services);
  CodemodeGlobal {
    name: name.to_owned(),
    spread: false,
    execute: Arc::new(move |args, api, cx| run(Arc::clone(&services), args, api, cx).boxed()),
  }
}

fn record_global(
  name: &str,
  field: &'static str,
  change: fn(&mut RunRecord, String),
) -> CodemodeGlobal {
  CodemodeGlobal {
    name: name.to_owned(),
    spread: false,
    execute: Arc::new(move |args, api, cx| {
      async move {
        let text = string_field(&to_serde(args.as_ref())?, "wf", field)?;
        update_run(&api, &cx, move |run| change(run, text)).await?;
        Ok(None)
      }
      .boxed()
    }),
  }
}

/// A host call's failure as the script sees it: its full error chain.
fn host_error(error: &anyhow::Error) -> SessionError {
  SessionError::error(format!("{error:#}"))
}

pub(super) fn to_serde(value: Option<&JsonValue>) -> SessionResult<Value> {
  serde_json::to_value(value).map_err(|error| SessionError::error(error.to_string()))
}

fn string_field(args: &Value, global: &str, key: &str) -> SessionResult<String> {
  args
    .get(key)
    .and_then(Value::as_str)
    .map(str::to_owned)
    .ok_or_else(|| SessionError::type_error(format!("{global}: {key} must be a string")))
}

/// Change the run record of the calling `workflow` call.
async fn update_run(
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  change: impl FnOnce(&mut RunRecord) + Send + 'static,
) -> SessionResult<()> {
  let run_id = api.task_id().to_string();
  let conversation_id = api.conversation_id();
  api
    .commit(
      move |tx| async move {
        let mut run = required_run(&tx, conversation_id, &run_id).await?;
        change(&mut run);
        tx_put_run(&tx, conversation_id, &run_id, &mut run).await
      },
      cx,
    )
    .await
}

/// The validated options of one `agent()` call.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AgentOptions {
  pub(super) label: Option<String>,
  pub(super) phase: Option<String>,
  pub(super) schema: Option<Value>,
  pub(super) model: Option<String>,
  pub(super) thinking: Option<String>,
  pub(super) access: Access,
}

/// What an agent may change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Access {
  /// A help leaf: reads, writes nothing.
  ReadOnly,
  /// A leaf of a writing batch: writes these files and directories.
  Writes(Vec<String>),
}

/// The options `agent(prompt, opts)` takes.
const AGENT_KEYS: [&str; 6] = ["label", "phase", "schema", "model", "effort", "scope"];

/// Why `agent(prompt, opts)`'s `opts` are refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(super) enum WorkflowOptionError {
  #[error("agent(prompt, opts): opts must be an object")]
  NotObject,
  #[error(
        "agent(prompt, opts): unknown option {key} ({})",
        AGENT_KEYS.join(", ")
    )]
  UnknownOption { key: String },
  #[error("agent(prompt, opts): {key} must be a non-empty string")]
  NotNonEmptyString { key: &'static str },
  #[error("agent(prompt, opts): schema must be a JSON Schema object")]
  SchemaNotObject,
  #[error("{}", NEEDS_FILES)]
  NoScope,
}

/// Validate `agent(prompt, opts)`'s `opts`.
///
/// # Errors
///
/// An unknown key, a value of the wrong type, or a `scope` that names no
/// file.
pub(super) fn agent_options(options: &Value) -> Result<AgentOptions, WorkflowOptionError> {
  let Value::Object(object) = options else {
    return Err(WorkflowOptionError::NotObject);
  };
  if let Some(key) = object
    .keys()
    .find(|key| !AGENT_KEYS.contains(&key.as_str()))
  {
    return Err(WorkflowOptionError::UnknownOption { key: key.clone() });
  }
  let text = |key: &'static str| {
    optional(object.get(key), super::non_blank, || {
      WorkflowOptionError::NotNonEmptyString { key }
    })
  };
  let schema = optional(object.get("schema"), Value::as_object, || {
    WorkflowOptionError::SchemaNotObject
  })?
  .cloned()
  .map(Value::Object);
  let access = optional(
    object.get("scope"),
    |scope| tree::scope(scope, str::trim),
    || WorkflowOptionError::NoScope,
  )?
  .map_or(Access::ReadOnly, Access::Writes);
  Ok(AgentOptions {
    label: text("label")?,
    phase: text("phase")?,
    schema,
    model: text("model")?,
    thinking: text("effort")?,
    access,
  })
}

/// The resume key of an `agent()` call: the hash of its prompt and
/// options (as JSON, in the order the script wrote them), and its occurrence among the
/// run's calls with the same pair.
#[must_use]
pub(super) fn resume_key(prompt: &str, options: &Value, occurrence: u32) -> String {
  let canonical = json!([prompt, options]).to_string();
  let digest = Sha256::digest(canonical.as_bytes());
  let mut head = [0_u8; 16];
  head.copy_from_slice(&digest[..16]);
  format!("{:032x}:{occurrence}", u128::from_be_bytes(head))
}

/// What a successful admission asks the caller to do with the run's row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Admission {
  /// Spawn the agent or reattach to it.
  Run,
  /// Replay its result or serve a cached answer from the earlier run.
  Answer,
}

/// A row status's wire tag (`bend/ffi_workflow.bend`).
fn status_tag(status: WorkflowAgentStatus) -> u32 {
  match status {
    WorkflowAgentStatus::Queued => 0,
    WorkflowAgentStatus::Running => 1,
    WorkflowAgentStatus::Done => 2,
    WorkflowAgentStatus::Failed => 3,
    WorkflowAgentStatus::Cancelled => 4,
    WorkflowAgentStatus::Cached => 5,
  }
}

/// Admit a call by its durable ordinal and reusable earlier answers.
/// Concurrency queues work; there is no lifetime agent allowance.
pub(super) fn admit<'a>(
  run: &'a mut RunRecord,
  resumed: Option<&RunRecord>,
  fresh: AgentRow,
) -> (Admission, &'a AgentRow) {
  let slot = run.agents.entry(fresh.ordinal);
  let prior = match &slot {
    btree_map::Entry::Vacant(_) => None,
    btree_map::Entry::Occupied(entry) => Some(status_tag(entry.get().status)),
  };
  let earlier: Vec<_> = resumed
    .into_iter()
    .flat_map(|run| run.agents.values())
    .collect();
  let mut request = Writer::new();
  request.tag(0);
  request.optional(prior, Writer::tag);
  // Key zero names this call. Number distinct earlier keys in ordinal order.
  request.count(0).count(earlier.len());
  if !earlier.is_empty() {
    let mut keys = HashMap::with_capacity(earlier.len() + 1);
    keys.insert(fresh.key.as_str(), 0);
    for row in &earlier {
      let next = keys.len();
      let key = *keys.entry(row.key.as_str()).or_insert(next);
      request.count(key).tag(status_tag(row.status));
    }
  }
  let (action, row) = Entry::WorkflowAdmission.evaluate(&mut request, |reader| {
    let existing = |action| {
      prior.map(|_| action).ok_or(WireError::Malformed {
        at: 0,
        expected: "a row of the current run",
      })
    };
    match reader.tag_of(4, "an admission")? {
      0 => Ok((existing(Admission::Answer)?, fresh)),
      1 => Ok((existing(Admission::Run)?, fresh)),
      2 => {
        let at = reader.count()?;
        let hit = earlier.get(at).ok_or(WireError::Malformed {
          at: 0,
          expected: "a row of the earlier run",
        })?;
        let cached = AgentRow {
          status: WorkflowAgentStatus::Cached,
          child_name: None,
          child_session_id: hit.child_session_id.clone(),
          result: hit.result.clone(),
          note: hit.note.clone(),
          ..fresh
        };
        Ok((Admission::Answer, cached))
      }
      3.. => Ok((Admission::Run, fresh)),
    }
  });
  (action, slot.or_insert(row))
}

fn note_of(text: &str) -> String {
  let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
  if compact.chars().count() <= NOTE_CHARS {
    return compact;
  }
  let kept: String = compact.chars().take(NOTE_CHARS - 1).collect();
  format!("{kept}…")
}

/// One `agent()` call as the script sends it.
struct Call {
  ordinal: u32,
  occurrence: u32,
  prompt: String,
  raw_options: Value,
  options: AgentOptions,
}

/// The call `args` of global `global` names.
fn call_of(args: &Value, global: &str) -> SessionResult<Call> {
  let number = |key: &str| {
    args
      .get(key)
      .and_then(Value::as_u64)
      .and_then(|number| u32::try_from(number).ok())
      .ok_or_else(|| SessionError::type_error(format!("{global}: {key} must be a whole number")))
  };
  let prompt = string_field(args, global, "prompt")?;
  let raw_options = args.get("options").cloned().unwrap_or_else(|| json!({}));
  // The script sees the option error as a TypeError message.
  let options =
    agent_options(&raw_options).map_err(|error| SessionError::type_error(error.to_string()))?;
  Ok(Call {
    ordinal: number("ordinal")?,
    occurrence: number("occurrence")?,
    prompt,
    raw_options,
    options,
  })
}

/// The row a call that spawns gets.
fn fresh_row(run_id: &str, call: &Call) -> AgentRow {
  AgentRow {
    ordinal: call.ordinal,
    label: call
      .options
      .label
      .clone()
      .unwrap_or_else(|| note_of(&call.prompt).chars().take(48).collect()),
    phase: call.options.phase.clone(),
    status: WorkflowAgentStatus::Queued,
    key: resume_key(&call.prompt, &call.raw_options, call.occurrence),
    child_name: Some(format!("wf{run_id}-{}", call.ordinal)),
    retries: Vec::new(),
    child_session_id: None,
    result: None,
    note: None,
    batch: None,
  }
}

/// What the start of a writing group decided.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum GroupStart {
  /// The agents of `batch` start now; `deferred` waits for concurrency
  /// or budget held by another active agent.
  Wave {
    batch: Option<Batch>,
    deferred: Vec<u32>,
  },
  /// The whole group is refused before any of its agents starts.
  Refused(String),
}

/// Whether any agent of the run can release reserved budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Writing {
  Running,
  Idle,
}

/// Where a writing group starts: its batch key, the cache the run takes
/// answers from, the session's tree facts, the conversation's batches,
/// and whether an agent of the run is active.
pub(super) struct GroupSite<'a> {
  /// The key of the batch the group's next wave forms: the ordinal of
  /// the request's first agent.
  pub(super) key: u32,
  pub(super) cache: Option<&'a RunRecord>,
  pub(super) facts: &'a Facts,
  pub(super) batches: &'a Batches,
  pub(super) writing: Writing,
  pub(super) slots: usize,
}

/// Whether `row` waits for a later wave: queued, in no batch.
fn reserved(row: &AgentRow) -> bool {
  row.batch.is_none() && row.status == WorkflowAgentStatus::Queued
}

/// `run` without the rows of `ordinals` reserved for a later wave.
fn released(mut run: RunRecord, ordinals: &[u32]) -> RunRecord {
  run
    .agents
    .retain(|ordinal, row| !ordinals.contains(ordinal) || !reserved(row));
  run
}

/// The agents of `ordinals` that wait for a later wave.
fn waiting(run: &RunRecord, ordinals: &[u32]) -> Vec<u32> {
  ordinals
    .iter()
    .copied()
    .filter(|ordinal| run.agents.get(ordinal).is_some_and(reserved))
    .collect()
}

/// Start the next wave of the writing group `writers` (fresh row and
/// scope, in call order) of `run` at `site`: the run's record after it,
/// and what started. The whole group's scope is checked before its first
/// wave; a refusal removes only its unstarted reservations.
pub(super) fn start_group(
  run: &RunRecord,
  site: &GroupSite<'_>,
  writers: Vec<(AgentRow, Vec<String>)>,
) -> (RunRecord, GroupStart) {
  let ordinals: Vec<u32> = writers.iter().map(|(row, _)| row.ordinal).collect();
  let mut trial = run.clone();
  let mut agents = Vec::new();
  for (row, scope) in writers {
    let ordinal = row.ordinal;
    match admit(&mut trial, site.cache, row) {
      (Admission::Run, _) => agents.push((ordinal, scope)),
      (Admission::Answer, _) => {}
    }
  }
  let running: Vec<u32> = agents.iter().map(|(ordinal, _)| *ordinal).collect();
  if running.is_empty() {
    let none = GroupStart::Wave {
      batch: None,
      deferred: Vec::new(),
    };
    return (trial, none);
  }
  match (
    site.batches.wave(site.facts, &agents, site.slots),
    site.writing,
  ) {
    (Err(refusal), _) => (
      released(trial, &ordinals),
      GroupStart::Refused(refusal.to_string()),
    ),
    (Ok(Wave::Full), Writing::Running) => {
      let wait = GroupStart::Wave {
        batch: None,
        deferred: running,
      };
      (trial, wait)
    }
    (Ok(Wave::Full), Writing::Idle) => (
      released(trial, &ordinals),
      GroupStart::Refused(BatchRefusal::NoRoom.to_string()),
    ),
    (Ok(Wave::Batch(batch)), _) => {
      for leaf in &batch.leaves {
        if let Some(row) = trial.agents.get_mut(&leaf.ordinal) {
          row.batch = Some(site.key);
        }
      }
      let deferred = running
        .into_iter()
        .filter(|ordinal| batch.leaves.iter().all(|leaf| leaf.ordinal != *ordinal))
        .collect();
      let wave = GroupStart::Wave {
        batch: Some(batch),
        deferred,
      };
      (trial, wave)
    }
  }
}

/// `wf.batch({agents, active, slots})`: validate the whole writing group
/// and reserve a budget-fitting wave within its acquired concurrency slots.
async fn batch(
  services: Arc<WorkflowServices>,
  args: Option<JsonValue>,
  api: Arc<dyn ToolExecutionApi>,
  cx: Context,
) -> SessionResult<Option<JsonValue>> {
  let args = to_serde(args.as_ref())?;
  let agents = args
    .get("agents")
    .and_then(Value::as_array)
    .filter(|agents| !agents.is_empty())
    .ok_or_else(|| SessionError::type_error("wf.batch: agents must be a non-empty list"))?;
  let calls = agents
    .iter()
    .map(|agent| call_of(agent, "wf.batch"))
    .collect::<SessionResult<Vec<_>>>()?;
  let key = calls[0].ordinal;
  let ordinals: Vec<u32> = calls.iter().map(|call| call.ordinal).collect();
  let count = args
    .get("active")
    .and_then(Value::as_u64)
    .ok_or_else(|| SessionError::type_error("wf.batch: active must be a whole number"))?;
  let slots = args
    .get("slots")
    .and_then(Value::as_u64)
    .ok_or_else(|| SessionError::type_error("wf.batch: slots must be a whole number"))?;
  let writing = if count == 0 {
    Writing::Idle
  } else {
    Writing::Running
  };
  let run_id = api.task_id().to_string();
  let conversation_id = api.conversation_id();
  let mut writers = Vec::with_capacity(calls.len());
  for call in calls {
    let row = fresh_row(&run_id, &call);
    let Access::Writes(scope) = call.options.access else {
      return Err(SessionError::type_error(NEEDS_FILES));
    };
    writers.push((row, scope));
  }
  let facts = host_call(&services, &api, "rlm.tree_facts", json!({}))
    .await
    .map_err(|e| host_error(&e))
    .and_then(|reply| {
      tree::facts(&reply).map_err(|error| SessionError::error(error.to_string()))
    })?;
  let batch_key = tree::batch_key(&run_id, key);
  let started = {
    api
      .commit(
        move |tx| async move {
          let runs = tx_runs(&tx, conversation_id).await?;
          let batches = tx_batches(&tx, conversation_id).await?;
          let run = runs.runs.get(&run_id).ok_or_else(|| no_record(&run_id))?;
          // A rerun of a call a restart cut off: its wave stands.
          if let Some(batch) = batches.batches.get(&batch_key) {
            let running: Vec<u32> = batch
              .leaves
              .iter()
              .filter(|leaf| ordinals.contains(&leaf.ordinal))
              .filter(|leaf| {
                run
                  .agents
                  .get(&leaf.ordinal)
                  .is_some_and(|row| !row.status.is_terminal())
              })
              .map(|leaf| leaf.ordinal)
              .collect();
            return Ok(Ok((running, waiting(run, &ordinals))));
          }
          let cache = run
            .resume_from
            .as_ref()
            .and_then(|from| runs.runs.get(from));
          let site = GroupSite {
            key,
            cache,
            facts: &facts,
            batches: &batches,
            writing,
            slots: usize::try_from(slots)
              .unwrap_or(usize::MAX)
              .min(run.concurrency as usize),
          };
          let (mut record, start) = start_group(run, &site, writers);
          let reply = match start {
            GroupStart::Refused(reason) => Err(reason),
            GroupStart::Wave { batch, deferred } => {
              let running: Vec<u32> = batch
                .iter()
                .flat_map(|batch| batch.leaves.iter().map(|leaf| leaf.ordinal))
                .collect();
              if let Some(batch) = batch {
                tx_put_batch(&tx, conversation_id, &batch_key, &batch).await?;
              }
              Ok((running, deferred))
            }
          };
          tx_put_run(&tx, conversation_id, &run_id, &mut record).await?;
          Ok(reply)
        },
        &cx,
      )
      .await?
  };
  let (running, deferred) = started.map_err(SessionError::error)?;
  to_script(json!({ "running": running, "deferred": deferred, "protocolVersion": 4 }))
}

/// How an agent's child spawns.
pub(super) enum Spawn {
  /// A read-only help leaf of the session.
  Help,
  /// A leaf of writing batch `batch`, with these spawn kwargs.
  Leaf {
    /// The batch's key (`batch_doc`).
    batch: String,
    units: usize,
    kwargs: Map<String, Value>,
  },
}

/// `wf.agent({ordinal, occurrence, prompt, options})`: `{result, cached}`.
/// A writing agent's result is `{result, conflicts}`.
async fn agent(
  services: Arc<WorkflowServices>,
  args: Option<JsonValue>,
  api: Arc<dyn ToolExecutionApi>,
  cx: Context,
) -> SessionResult<Option<JsonValue>> {
  let call = call_of(&to_serde(args.as_ref())?, "wf.agent")?;
  let run_id = api.task_id().to_string();
  let conversation_id = api.conversation_id();
  let fresh = fresh_row(&run_id, &call);
  let ordinal = call.ordinal;
  let (admission, batch) = {
    api
      .commit(
        move |tx| async move {
          let mut run = required_run(&tx, conversation_id, &run_id).await?;
          let resumed = match &run.resume_from {
            Some(from) => tx_run(&tx, conversation_id, from).await?,
            None => None,
          };
          let (action, row) = admit(&mut run, resumed.as_ref(), fresh);
          let admission = (action, row.clone());
          tx_put_run(&tx, conversation_id, &run_id, &mut run).await?;
          let key = admission.1.batch;
          let batch = match key {
            Some(first) => {
              let key = tree::batch_key(&run_id, first);
              let batch = tx_batches(&tx, conversation_id)
                .await?
                .batches
                .swap_remove(&key);
              batch.map(|batch| (key, batch))
            }
            None => None,
          };
          Ok((admission, batch))
        },
        &cx,
      )
      .await?
  };
  let row = match admission {
    (Admission::Answer, row) => return answer_value(row.result.as_ref(), row.status),
    (Admission::Run, row) => row,
  };
  let spawn = match (&call.options.access, batch) {
    (Access::ReadOnly, None) => Spawn::Help,
    (Access::Writes(_), Some((key, batch))) => {
      let place = batch_crown(&batch)
        .ok()
        .and_then(|crown| place(&batch, &crown, ordinal))
        .ok_or_else(|| {
          SessionError::error(format!(
            "wf.agent: agent {ordinal} has no place in its batch"
          ))
        })?;
      Spawn::Leaf {
        batch: key,
        units: batch.units.len(),
        kwargs: tree::leaf_kwargs(&batch, &place),
      }
    }
    (Access::Writes(_), None) | (Access::ReadOnly, Some(_)) => {
      return Err(SessionError::error(format!(
        "wf.agent: agent {ordinal} was not admitted in a writing batch"
      )))
    }
  };
  let (result, status) = run_agent(&services, &api, &cx, &row, &call, &spawn).await?;
  answer_value(result.as_ref(), status)
}

/// A `serde_json` value as the script sees it: the global's reply, or the
/// conversion's failure as the error.
pub(super) fn to_script(value: Value) -> SessionResult<Option<JsonValue>> {
  serde_json::from_value(value)
    .map(Some)
    .map_err(|error| SessionError::error(error.to_string()))
}

fn answer_value(
  result: Option<&Value>,
  status: WorkflowAgentStatus,
) -> SessionResult<Option<JsonValue>> {
  to_script(json!({
    "result": result,
    "cached": status == WorkflowAgentStatus::Cached,
    "ok": matches!(status, WorkflowAgentStatus::Done | WorkflowAgentStatus::Cached),
    "protocolVersion": 4,
  }))
}

/// The task line that tells an agent what it may change.
pub(super) fn access_line(access: &Access) -> String {
  match access {
        Access::ReadOnly => READ_ONLY.to_owned(),
        Access::Writes(scope) => format!(
            "Write only inside: {}. Changes elsewhere return to the workflow as conflicts and are not applied.\n\n",
            scope.join(", ")
        ),
    }
}

/// Run the child of `row` to its end; what the script gets (`None`:
/// `null`). A writing agent's end goes into its batch, whose integrators
/// it completes; its result carries the paths that came back as
/// conflicts.
async fn run_agent(
  services: &WorkflowServices,
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  row: &AgentRow,
  call: &Call,
  spawn: &Spawn,
) -> SessionResult<(Option<Value>, WorkflowAgentStatus)> {
  let Some(name) = row.child_name.as_deref() else {
    return Ok((row.result.clone(), row.status));
  };
  let options = &call.options;
  let head = format!(
    "{AGENT_PREAMBLE}{}{}",
    access_line(&options.access),
    call.prompt
  );
  let full_prompt = options
        .schema
        .as_ref()
        .map(|schema| {
            format!(
                "{head}\n\nEnd your final message with one ```json fenced block holding a JSON value that matches this JSON Schema:\n{schema}"
            )
        })
        .unwrap_or(head);
  let ordinal = row.ordinal;
  let host = Host { services, api, cx };
  let (first, wrote) = answer_of(host, name, &full_prompt, options, spawn, ordinal).await?;
  let (outcome, written) = match first {
    Ok(answer) => match &options.schema {
      None => (Ok(Value::String(answer)), wrote),
      Some(schema) => match checked(&answer, schema) {
        Ok(value) => (Ok(value), wrote),
        Err(mismatch) => {
          let retry = format!(
                        "{full_prompt}\n\nAn earlier attempt answered this, which does not match the schema ({mismatch}):\n{answer}\n\nAnswer again; end with the matching ```json block."
                    );
          let retry_name = format!("{name}r");
          record_child(api, cx, ordinal, retry_name.clone()).await?;
          let (second, again) =
            answer_of(host, &retry_name, &retry, options, spawn, ordinal).await?;
          let checked = second
            .and_then(|second| checked(&second, schema).map_err(AgentFailure::MismatchAfterRetry));
          (checked, wrote.then(again))
        }
      },
    },
    Err(error) => (Err(error), wrote),
  };
  let mut problem = None;
  let (status, note, batch_outcome, value) = match outcome {
    Ok(value) => {
      let note = note_of(&answer_text(&value));
      (
        WorkflowAgentStatus::Done,
        note,
        Outcome::Finished,
        Some(value),
      )
    }
    // The row's note is where the failure becomes text; the run's
    // problems carry it to the report.
    Err(error) => {
      cancel_agent_children(services, api, cx, ordinal).await?;
      let note = note_of(&error.to_string());
      problem = Some(format!("agent {ordinal} ({}) failed: {note}", row.label));
      (WorkflowAgentStatus::Failed, note, Outcome::Failed, None)
    }
  };
  let (result, end) = match spawn {
    Spawn::Help => (value, None),
    Spawn::Leaf { batch, units, .. } => (
      value.map(|value| json!({ "result": value, "conflicts": written.conflicts })),
      Some((batch.clone(), batch_outcome, written.patch_over(*units))),
    ),
  };
  let stored = result.clone();
  let run_id = api.task_id().to_string();
  let conversation_id = api.conversation_id();
  api
    .commit(
      move |tx| async move {
        let mut run = required_run(&tx, conversation_id, &run_id).await?;
        if let Some(agent) = run.agents.get_mut(&ordinal) {
          agent.status = status;
          agent.result = stored;
          agent.note = Some(note);
        }
        if let Some(line) = problem {
          run.push_problem(line);
        }
        tx_put_run(&tx, conversation_id, &run_id, &mut run).await?;
        if let Some((key, outcome, patch)) = end {
          tx_end(&tx, conversation_id, &key, ordinal, outcome, patch).await?;
        }
        Ok(())
      },
      cx,
    )
    .await?;
  Ok((result, status))
}

/// A failed collection does not establish that its child stopped. Inspect
/// durable identities (including retries) before releasing its scope.
async fn cancel_agent_children(
  services: &WorkflowServices,
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  ordinal: u32,
) -> SessionResult<()> {
  let harness = services.harness.require()?;
  let runs = super::run_doc::read_runs(&harness, api.conversation_id(), cx).await?;
  if let Some(row) = runs
    .runs
    .get(&api.task_id().to_string())
    .and_then(|run| run.agents.get(&ordinal))
  {
    for name in row.child_names() {
      crate::durable::children::cancel_child(&harness, api.conversation_id(), name, cx)
        .await
        .map_err(|error| SessionError::error(format!("{error:#}")))?;
    }
  }
  Ok(())
}

/// Name `child` on agent `ordinal`'s row before it spawns, so a cancel of
/// the run reaches it.
async fn record_child(
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  ordinal: u32,
  child: String,
) -> SessionResult<()> {
  update_run(api, cx, move |run| {
    if let Some(agent) = run.agents.get_mut(&ordinal) {
      if !agent.retries.contains(&child) {
        agent.retries.push(child);
      }
    }
  })
  .await
}

/// The answer of the agent's child `name`, or why it has none, and what
/// its children wrote. A child interrupted from outside (its parent's
/// worker crashed, or its own worker died) runs once more as `<name>i`.
async fn answer_of(
  host: Host<'_>,
  name: &str,
  prompt: &str,
  options: &AgentOptions,
  spawn: &Spawn,
  ordinal: u32,
) -> SessionResult<(Result<String, AgentFailure>, Written)> {
  let (interrupted, wrote) = match settle_child(host, name, prompt, options, spawn, ordinal).await?
  {
    (ChildEnd::Settled(answer), wrote) => return Ok((answer, wrote)),
    (ChildEnd::Interrupted(error), wrote) => (error, wrote),
  };
  let restart = format!("{name}i");
  record_child(host.api, host.cx, ordinal, restart.clone()).await?;
  let (end, again) = settle_child(host, &restart, prompt, options, spawn, ordinal).await?;
  let answer = match end {
    ChildEnd::Settled(answer) => answer,
    ChildEnd::Interrupted(again) => Err(AgentFailure::InterruptedTwice {
      first: Box::new(interrupted),
      again: Box::new(again),
    }),
  };
  Ok((answer, wrote.then(again)))
}

fn checked(answer: &str, schema: &Value) -> Result<Value, AnswerCheckError> {
  let value = extract_json(answer).ok_or(AnswerCheckError::NoJson)?;
  validate(&value, schema)?;
  Ok(value)
}

/// Why an answer does not serve an `agent()` call with a schema.
#[derive(Debug, thiserror::Error)]
enum AnswerCheckError {
  #[error("the answer holds no JSON value")]
  NoJson,
  #[error(transparent)]
  Mismatch(#[from] SchemaMismatch),
}

/// Why an agent gave no answer the script can use.
#[derive(Debug, thiserror::Error)]
enum AgentFailure {
  /// A host request (`rlm.run`, `rlm.collect`, `rlm.answer`) failed.
  #[error("{0:#}")]
  Host(#[source] anyhow::Error),
  /// `rlm.answer` settled the child without a status.
  #[error("rlm.answer gave no status for agent {name}")]
  NoStatus { name: String },
  /// The child finished without an answer.
  #[error("the agent ended without an answer")]
  NoAnswer,
  /// The child ended with this error text from `rlm.answer`.
  #[error("{error}")]
  Reported { error: String },
  /// The child ended with this status and no error text.
  #[error("the agent ended {status}")]
  Ended { status: String },
  /// The child and its restart were both interrupted.
  #[error("the agent was interrupted twice: {first}; then: {again}")]
  InterruptedTwice {
    first: Box<AgentFailure>,
    #[source]
    again: Box<AgentFailure>,
  },
  /// The retry's answer did not serve the schema either.
  #[error("schema mismatch after a retry: {0}")]
  MismatchAfterRetry(#[source] AnswerCheckError),
}

/// How a child ended.
enum ChildEnd {
  Settled(Result<String, AgentFailure>),
  /// The child never got its task, or it stopped mid-run for a reason
  /// outside its own work (its parent's worker crashed, or its own
  /// worker died): running it again can succeed.
  Interrupted(AgentFailure),
}

async fn host_call(
  services: &WorkflowServices,
  api: &Arc<dyn ToolExecutionApi>,
  request_type: &str,
  data: Value,
) -> anyhow::Result<Value> {
  let handler = services.host_requests.get(request_type).ok_or_else(|| {
    anyhow::anyhow!("dynamic workflows need the eukhe daemon ({request_type} is not available)")
  })?;
  handler(HostCall {
    data,
    cell_source_code: None,
    call: Some(Arc::clone(api)),
    signal: None,
  })
  .await
}

/// Spawn (or find, after a restart) the silent child `name` and wait for
/// its end: how it ended and what it wrote.
async fn settle_child(
  host: Host<'_>,
  name: &str,
  prompt: &str,
  options: &AgentOptions,
  spawn: &Spawn,
  ordinal: u32,
) -> SessionResult<(ChildEnd, Written)> {
  Ok(
    match settled_state(host, name, prompt, options, spawn, ordinal).await? {
      Err(failure) => (ChildEnd::Settled(Err(failure)), Written::default()),
      Ok(state) => (end_of(name, &state)?, tree::written(&state)),
    },
  )
}

/// The spawn kwargs of the child `name`: a help leaf's, or a writing
/// leaf's with its place in the batch.
pub(super) fn spawn_kwargs(name: &str, options: &AgentOptions, spawn: &Spawn) -> Value {
  let mut kwargs = Map::new();
  kwargs.insert("name".to_owned(), json!(name));
  kwargs.insert("label".to_owned(), json!(options.label));
  kwargs.insert("phase".to_owned(), json!(options.phase));
  kwargs.insert("model".to_owned(), json!(options.model));
  kwargs.insert("thinking".to_owned(), json!(options.thinking));
  kwargs.insert("report".to_owned(), json!("silent"));
  match spawn {
    Spawn::Help => {}
    Spawn::Leaf { kwargs: leaf, .. } => kwargs.extend(leaf.clone()),
  }
  Value::Object(kwargs)
}

/// The settled `rlm.answer` state of the child `name`, spawned unless an
/// earlier attempt of this call did (a restart cut the call off: the
/// call reattaches to it); a host failure on the way.
async fn settled_state(
  host: Host<'_>,
  name: &str,
  prompt: &str,
  options: &AgentOptions,
  spawn: &Spawn,
  ordinal: u32,
) -> SessionResult<Result<Value, AgentFailure>> {
  let Host { services, api, cx } = host;
  let answer = || host_call(services, api, "rlm.answer", json!({ "target": name }));
  let answer_after = |request, data| async move {
    host_call(services, api, request, data).await?;
    answer().await
  };
  let is_settled = |state: &Value| state.get("settled") == Some(&Value::Bool(true));
  let found = match answer().await {
    Err(error) if format!("{error:#}").starts_with(NO_SUCH_CHILD) => {
      let kwargs = spawn_kwargs(name, options, spawn);
      answer_after("rlm.run", json!({ "prompt": prompt, "kwargs": kwargs })).await
    }
    found => found,
  };
  let found = match found {
    Ok(found) => found,
    Err(error) => return Ok(Err(AgentFailure::Host(error))),
  };
  let session_id = found
    .get("sessionId")
    .and_then(Value::as_str)
    .map(str::to_owned);
  update_run(api, cx, move |run| {
    if let Some(agent) = run.agents.get_mut(&ordinal) {
      if !agent.status.is_terminal() {
        agent.status = WorkflowAgentStatus::Running;
      }
      agent.child_session_id = session_id;
    }
  })
  .await?;
  let mut state = found;
  let pace = Duration::from_millis(500);
  loop {
    if is_settled(&state) {
      return Ok(Ok(state));
    }
    if let Some(error) = aborted(cx) {
      return Err(error);
    }
    let started = tokio::time::Instant::now();
    state = match answer_after(
      "rlm.collect",
      json!({ "targets": [name], "timeout_ms": COLLECT_WAIT_MS }),
    )
    .await
    {
      Ok(state) => state,
      Err(error) => return Ok(Err(AgentFailure::Host(error))),
    };
    // A collect that answers at once (its row settled, the answer not
    // yet kept, or a user message waits for the session's turn): pace
    // the polls.
    if started.elapsed() < pace && !is_settled(&state) {
      tokio::time::sleep(pace).await;
    }
  }
}

/// How the child `name` of the settled `state` ended.
fn end_of(name: &str, state: &Value) -> SessionResult<ChildEnd> {
  let Some(status) = state.get("status").and_then(Value::as_str) else {
    return Ok(ChildEnd::Settled(Err(AgentFailure::NoStatus {
      name: name.to_owned(),
    })));
  };
  let error = |other: &str| {
    state.get("error").and_then(Value::as_str).map_or_else(
      || AgentFailure::Ended {
        status: other.to_owned(),
      },
      |error| AgentFailure::Reported {
        error: error.to_owned(),
      },
    )
  };
  let failure = serde_json::from_value::<Option<ChildFailure>>(
    state.get("failure").cloned().unwrap_or(Value::Null),
  )
  .map_err(|error| SessionError::error(format!("rlm.answer failure: {error}")))?;
  if status == "done" {
    let answer = state
      .get("answer")
      .and_then(Value::as_str)
      .map(str::to_owned)
      .ok_or(AgentFailure::NoAnswer);
    return Ok(ChildEnd::Settled(answer));
  }
  Ok(match failure {
    Some(ChildFailure::Interrupted | ChildFailure::WorkerExited | ChildFailure::Undelivered) => {
      ChildEnd::Interrupted(error(status))
    }
    None
    | Some(
      ChildFailure::Provider { .. }
      | ChildFailure::Aborted
      | ChildFailure::Stalled
      | ChildFailure::Unreachable,
    ) => ChildEnd::Settled(Err(error(status))),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use eukhe_types::pi_ai::StreamFailureKind;

  #[test]
  fn every_child_failure_is_failed_or_restartable_never_an_answer() {
    let failures = [
      ChildFailure::Aborted,
      ChildFailure::Interrupted,
      ChildFailure::WorkerExited,
      ChildFailure::Undelivered,
      ChildFailure::Stalled,
      ChildFailure::Unreachable,
    ]
    .into_iter()
    .chain(
      StreamFailureKind::ALL
        .iter()
        .copied()
        .map(|kind| ChildFailure::Provider { kind }),
    );
    for failure in failures {
      let state = json!({
        "status": "failed",
        "answer": "partial output is not success",
        "error": "failed child",
        "failure": failure,
      });
      assert!(matches!(
        end_of("child", &state).expect("typed failure"),
        ChildEnd::Settled(Err(_)) | ChildEnd::Interrupted(_)
      ));
    }
    for state in [
      json!({}),
      json!({ "status": "done" }),
      json!({ "status": "failed", "error": "failed" }),
      json!({ "status": "cancelled" }),
      json!({ "status": "unknown" }),
    ] {
      assert!(matches!(
        end_of("child", &state).expect("state"),
        ChildEnd::Settled(Err(_))
      ));
    }
    assert!(end_of(
      "child",
      &json!({
        "status": "failed", "failure": { "cause": "invalid" },
      })
    )
    .is_err());
  }

  #[test]
  fn schema_null_is_an_answer_but_missing_or_invalid_json_is_not() {
    assert_eq!(
      checked("```json\nnull\n```", &json!({ "type": "null" })).expect("valid null"),
      Value::Null,
    );
    assert!(checked("no JSON", &json!({ "type": "null" })).is_err());
    assert!(checked("```json\nfalse\n```", &json!({ "type": "null" })).is_err());
  }
}

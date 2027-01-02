use std::collections::{btree_map, HashMap};
use std::future::Future;
use std::sync::Arc;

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
use crate::execution::rlm::{aborted, optional};
use crate::session::deps::{HarnessCell, HostCall, HostRequestRegistry};

pub(super) struct WorkflowServices {
  pub(super) host_requests: HostRequestRegistry,
  pub(super) harness: HarnessCell,
}

#[derive(Clone, Copy)]
struct Host<'a> {
  services: &'a WorkflowServices,
  api: &'a Arc<dyn ToolExecutionApi>,
  cx: &'a Context,
}

const COLLECT_WAIT_MS: u64 = 30_000;
const NO_SUCH_CHILD: &str = "No direct RLM child matches";
const NOTE_CHARS: usize = 160;

const AGENT_PREAMBLE: &str = "You are one agent of a dynamic workflow. Do the task below completely. Your final message is returned verbatim to the orchestrating script, so end with the full result, not a summary of your process.\n\n";
const READ_ONLY: &str = "You are read-only: read, search and report. You have no shell or network and cannot run builds or tests. Report any checks you could not run as unverified, never as passed.\n\n";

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
        update_run(&api, &cx, move |run| {
          change(run, text);
          Ok(())
        })
        .await?;
        Ok(None)
      }
      .boxed()
    }),
  }
}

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

async fn update_run(
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  change: impl FnOnce(&mut RunRecord) -> SessionResult<()> + Send + 'static,
) -> SessionResult<()> {
  let run_id = api.task_id().to_string();
  let conversation_id = api.conversation_id();
  api
    .commit(
      move |tx| async move {
        let mut run = required_run(&tx, conversation_id, &run_id).await?;
        change(&mut run)?;
        tx_put_run(&tx, conversation_id, &run_id, &mut run).await
      },
      cx,
    )
    .await
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct AgentOptions {
  pub(super) label: String,
  pub(super) phase: Option<String>,
  pub(super) schema: Option<Value>,
  pub(super) model: Option<String>,
  pub(super) thinking: Option<String>,
  pub(super) access: Access,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Access {
  ReadOnly,
  Writes(Vec<String>),
}

fn assignment(access: &Access, phase: Option<&str>, ordinal: u32) -> String {
  let (role, path) = match access {
    Access::ReadOnly => ("Reader", None),
    Access::Writes(paths) => ("Writer", paths.first()),
  };
  let name = format!("{} {ordinal}", phase.unwrap_or(role));
  match path {
    Some(path) => format!("{name} · {path}"),
    None => name,
  }
}

const AGENT_KEYS: [&str; 6] = ["label", "phase", "schema", "model", "effort", "scope"];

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

/// # Errors
pub(super) fn agent_options(
  options: &Value,
  ordinal: u32,
) -> Result<AgentOptions, WorkflowOptionError> {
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
  let label = text("label")?;
  let phase = text("phase")?;
  Ok(AgentOptions {
    label: label.unwrap_or_else(|| assignment(&access, phase.as_deref(), ordinal)),
    phase,
    schema,
    model: text("model")?,
    thinking: text("effort")?,
    access,
  })
}

#[must_use]
pub(super) fn resume_key(prompt: &str, options: &Value, occurrence: u32) -> String {
  let canonical = json!([prompt, options]).to_string();
  let digest = Sha256::digest(canonical.as_bytes());
  let mut head = [0_u8; 16];
  head.copy_from_slice(&digest[..16]);
  format!("{:032x}:{occurrence}", u128::from_be_bytes(head))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Admission {
  Run,
  Answer,
}

/// A row status's wire tag (`bend/ffi_workflow.bend`), in the table's
/// enum order.
const STATUS_TAGS: &[(WorkflowAgentStatus, u32)] = &[
  (WorkflowAgentStatus::Queued, 0),
  (WorkflowAgentStatus::Running, 1),
  (WorkflowAgentStatus::Done, 2),
  (WorkflowAgentStatus::Failed, 3),
  (WorkflowAgentStatus::Cancelled, 4),
  (WorkflowAgentStatus::Cached, 5),
];

fn status_tag(status: WorkflowAgentStatus) -> u32 {
  STATUS_TAGS
    .iter()
    .find(|(known, _)| *known == status)
    .map_or(0, |(_, tag)| *tag)
}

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
        let Some(hit) = earlier.get(at) else {
          return Err(WireError::Malformed {
            at: 0,
            expected: "a row of the earlier run",
          });
        };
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

struct Call {
  ordinal: u32,
  occurrence: u32,
  prompt: String,
  raw_options: Value,
  options: AgentOptions,
}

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
  let ordinal = number("ordinal")?;
  let options = agent_options(&raw_options, ordinal)
    .map_err(|error| SessionError::type_error(error.to_string()))?;
  Ok(Call {
    ordinal,
    occurrence: number("occurrence")?,
    prompt,
    raw_options,
    options,
  })
}

fn fresh_row(run_id: &str, call: &Call) -> AgentRow {
  AgentRow {
    ordinal: call.ordinal,
    label: call.options.label.clone(),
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

#[derive(Debug, Clone, PartialEq)]
pub(super) enum GroupStart {
  Wave {
    batch: Option<Batch>,
    deferred: Vec<u32>,
  },
  Refused(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Writing {
  Running,
  Idle,
}

pub(super) struct GroupSite<'a> {
  pub(super) key: u32,
  pub(super) cache: Option<&'a RunRecord>,
  pub(super) facts: &'a Facts,
  pub(super) batches: &'a Batches,
  pub(super) writing: Writing,
  pub(super) slots: usize,
}

fn reserved(row: &AgentRow) -> bool {
  row.batch.is_none() && row.status == WorkflowAgentStatus::Queued
}

fn released(mut run: RunRecord, ordinals: &[u32]) -> RunRecord {
  run
    .agents
    .retain(|ordinal, row| !ordinals.contains(ordinal) || !reserved(row));
  run
}

fn waiting(run: &RunRecord, ordinals: &[u32]) -> Vec<u32> {
  ordinals
    .iter()
    .copied()
    .filter(|ordinal| run.agents.get(ordinal).is_some_and(reserved))
    .collect()
}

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

async fn batch(
  services: Arc<WorkflowServices>,
  args: Option<JsonValue>,
  api: Arc<dyn ToolExecutionApi>,
  cx: Context,
) -> SessionResult<Option<JsonValue>> {
  let args = to_serde(args.as_ref())?;
  let Some(agents) = args
    .get("agents")
    .and_then(Value::as_array)
    .filter(|agents| !agents.is_empty())
  else {
    return Err(::core::convert::Into::into(SessionError::type_error(
      "wf.batch: agents must be a non-empty list",
    )));
  };
  let calls = agents
    .iter()
    .map(|agent| call_of(agent, "wf.batch"))
    .collect::<SessionResult<Vec<_>>>()?;
  let key = calls[0].ordinal;
  let ordinals: Vec<u32> = calls.iter().map(|call| call.ordinal).collect();
  let Some(count) = args.get("active").and_then(Value::as_u64) else {
    return Err(::core::convert::Into::into(SessionError::type_error(
      "wf.batch: active must be a whole number",
    )));
  };
  let Some(slots) = args.get("slots").and_then(Value::as_u64) else {
    return Err(::core::convert::Into::into(SessionError::type_error(
      "wf.batch: slots must be a whole number",
    )));
  };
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
          let mut runs = tx_runs(&tx, conversation_id).await?;
          let batches = tx_batches(&tx, conversation_id).await?;
          let Some(run) = runs.runs.swap_remove(&run_id) else {
            return Err(::core::convert::Into::into(no_record(&run_id)));
          };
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
            return Ok(Ok((running, waiting(&run, &ordinals))));
          }
          let mut cache = run
            .resume_from
            .as_ref()
            .and_then(|from| runs.runs.swap_remove(from));
          if let Some(previous) = &mut cache {
            let children =
              crate::orchestration::children::tx_children(&tx, conversation_id).await?;
            let failed: std::collections::HashSet<_> = children
              .children
              .values()
              .filter(|child| {
                matches!(
                  child.run.failure(),
                  Some(ChildFailure::Handback | ChildFailure::Acceptance)
                )
              })
              .map(|child| child.session_id.as_str())
              .collect();
            if !failed.is_empty() {
              previous.agents.retain(|_, agent| {
                !agent
                  .child_session_id
                  .as_deref()
                  .is_some_and(|id| failed.contains(id))
              });
            }
          }
          let site = GroupSite {
            key,
            cache: cache.as_ref(),
            facts: &facts,
            batches: &batches,
            writing,
            slots: usize::try_from(slots)
              .unwrap_or(usize::MAX)
              .min(run.concurrency as usize),
          };
          let (mut record, start) = start_group(&run, &site, writers);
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

pub(super) enum Spawn {
  Help,
  Leaf {
    batch: String,
    units: usize,
    kwargs: Map<String, Value>,
  },
}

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
          let resumed = if let Some(from) = &run.resume_from {
            tx_run(&tx, conversation_id, from).await?
          } else {
            None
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
  let (state, row) = admission;
  let row = if state == Admission::Answer {
    return answer_value(row.result.as_ref(), row.status);
  } else {
    row
  };
  let spawn = match (&call.options.access, batch) {
    (Access::ReadOnly, None) => Spawn::Help,
    (Access::Writes(_), Some((key, batch))) => {
      let Some(place) = batch_crown(&batch)
        .ok()
        .and_then(|crown| place(&batch, &crown, ordinal))
      else {
        return Err(::core::convert::Into::into({
          SessionError::error(format!(
            "wf.agent: agent {ordinal} has no place in its batch"
          ))
        }));
      };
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

pub(super) fn access_line(access: &Access) -> String {
  if let Access::Writes(scope) = access {
    format!(
      "Write only inside: {}. Changes elsewhere return to the workflow as conflicts and are not applied.\n\n",
      scope.join(", ")
    )
  } else {
    READ_ONLY.to_owned()
  }
}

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
  let mut attempt = Attempt {
    ordinal,
    session_id: None,
  };
  let (first, wrote) = answer_of(host, name, &full_prompt, options, spawn, &mut attempt).await?;
  let (outcome, written) = match first {
    Ok(answer) => {
      if let Some(schema) = &options.schema {
        match checked(&answer, schema) {
          Ok(value) => (Ok(value), wrote),
          Err(mismatch) => {
            let retry = format!(
                      "{full_prompt}\n\nAn earlier attempt answered this, which does not match the schema ({mismatch}):\n{answer}\n\nAnswer again; end with the matching ```json block."
                  );
            let retry_name = format!("{name}r");
            record_child(api, cx, ordinal, retry_name.clone()).await?;
            let (second, again) =
              answer_of(host, &retry_name, &retry, options, spawn, &mut attempt).await?;
            let checked = second.and_then(|second| {
              checked(&second, schema).map_err(AgentFailure::MismatchAfterRetry)
            });
            (checked, wrote.then(again))
          }
        }
      } else {
        (Ok(Value::String(answer)), wrote)
      }
    }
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
    Err(error) => {
      cancel_agent_children(services, api, cx, ordinal).await?;
      let note = note_of(&error.to_string());
      let (status, action) = match error {
        AgentFailure::Cancelled { .. } => (WorkflowAgentStatus::Cancelled, "cancelled"),
        _ => (WorkflowAgentStatus::Failed, "failed"),
      };
      problem = Some(format!("agent {ordinal} ({}) {action}: {error}", row.label));
      (status, note, Outcome::Failed, None)
    }
  };
  let (result, end) = if let Spawn::Leaf { batch, units, .. } = spawn {
    (
      value.map(|value| json!({ "result": value, "conflicts": written.conflicts })),
      Some((batch.clone(), batch_outcome, written.patch_over(*units))),
    )
  } else {
    (value, None)
  };
  let stored = result.clone();
  let run_id = api.task_id().to_string();
  let conversation_id = api.conversation_id();
  api
    .commit(
      move |tx| async move {
        let mut run = required_run(&tx, conversation_id, &run_id).await?;
        let agent = run.update_agent(ordinal, status, attempt.session_id)?;
        agent.result = stored;
        agent.note = Some(note);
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
      crate::orchestration::children::cancel_child(&harness, api.conversation_id(), name, cx)
        .await
        .map_err(|error| SessionError::error(format!("{error:#}")))?;
    }
  }
  Ok(())
}

async fn record_child(
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  ordinal: u32,
  child: String,
) -> SessionResult<()> {
  update_run(api, cx, move |run| {
    let agent = run.live_agent(ordinal)?;
    if !agent.retries.contains(&child) {
      agent.retries.push(child);
      agent.status = WorkflowAgentStatus::Queued;
      agent.child_session_id = None;
    }
    Ok(())
  })
  .await
}

struct Attempt {
  ordinal: u32,
  session_id: Option<String>,
}

async fn answer_of(
  host: Host<'_>,
  name: &str,
  prompt: &str,
  options: &AgentOptions,
  spawn: &Spawn,
  attempt: &mut Attempt,
) -> SessionResult<(Result<String, AgentFailure>, Written)> {
  let (interrupted, wrote) = match settle_child(host, name, prompt, options, spawn, attempt).await?
  {
    (ChildEnd::Settled(answer), wrote) => return Ok((answer, wrote)),
    (ChildEnd::Interrupted(error), wrote) => (error, wrote),
  };
  let restart = format!("{name}i");
  record_child(host.api, host.cx, attempt.ordinal, restart.clone()).await?;
  let (end, again) = settle_child(host, &restart, prompt, options, spawn, attempt).await?;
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
  let Some(value) = extract_json(answer) else {
    return Err(AnswerCheckError::NoJson);
  };
  validate(&value, schema)?;
  Ok(value)
}

#[derive(Debug, thiserror::Error)]
enum AnswerCheckError {
  #[error("the answer holds no JSON value")]
  NoJson,
  #[error(transparent)]
  Mismatch(#[from] SchemaMismatch),
}

#[derive(Debug, thiserror::Error)]
enum AgentFailure {
  #[error("{0:#}")]
  Host(#[source] anyhow::Error),
  #[error("rlm.answer gave no status for agent {name}")]
  NoStatus { name: String },
  #[error("the agent ended without an answer")]
  NoAnswer,
  #[error("{error}")]
  Cancelled { error: String },
  #[error("{error}")]
  Reported { error: String },
  #[error("the agent ended {status}")]
  Ended { status: String },
  #[error("the agent was interrupted twice: {first}; then: {again}")]
  InterruptedTwice {
    first: Box<AgentFailure>,
    #[source]
    again: Box<AgentFailure>,
  },
  #[error("schema mismatch after a retry: {0}")]
  MismatchAfterRetry(#[source] AnswerCheckError),
}

enum ChildEnd {
  Settled(Result<String, AgentFailure>),
  Interrupted(AgentFailure),
}

async fn host_call(
  services: &WorkflowServices,
  api: &Arc<dyn ToolExecutionApi>,
  request_type: &str,
  data: Value,
) -> anyhow::Result<Value> {
  let Some(handler) = services.host_requests.get(request_type) else {
    return Err(::core::convert::Into::into({
      anyhow::anyhow!("dynamic workflows need the eukhe daemon ({request_type} is not available)")
    }));
  };
  handler(HostCall {
    data,
    cell_source_code: None,
    call: Some(Arc::clone(api)),
    signal: None,
  })
  .await
}

async fn settle_child(
  host: Host<'_>,
  name: &str,
  prompt: &str,
  options: &AgentOptions,
  spawn: &Spawn,
  attempt: &mut Attempt,
) -> SessionResult<(ChildEnd, Written)> {
  Ok(
    match settled_state(host, name, prompt, options, spawn, attempt).await? {
      Err(failure) => (ChildEnd::Settled(Err(failure)), Written::default()),
      Ok(state) => (end_of(name, &state)?, tree::written(&state)),
    },
  )
}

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

impl Attempt {
  fn observe(&mut self, state: &Value) -> Result<Option<WorkflowAgentStatus>, AgentFailure> {
    if let Some(id) = state.get("sessionId").and_then(Value::as_str) {
      if self.session_id.as_deref() != Some(id) {
        self.session_id = Some(id.to_owned());
      }
    }
    match (
      state.get("settled").and_then(Value::as_bool),
      state.get("status").and_then(Value::as_str),
    ) {
      (Some(true), _) => Ok(None),
      (Some(false), Some("queued")) => Ok(Some(WorkflowAgentStatus::Queued)),
      (Some(false), Some("running")) => Ok(Some(WorkflowAgentStatus::Running)),
      _ => Err(AgentFailure::Host(anyhow::anyhow!(
        "rlm.answer gave invalid child progress"
      ))),
    }
  }
}

async fn settled_state(
  host: Host<'_>,
  name: &str,
  prompt: &str,
  options: &AgentOptions,
  spawn: &Spawn,
  attempt: &mut Attempt,
) -> SessionResult<Result<Value, AgentFailure>> {
  let Host { services, api, cx } = host;
  let answer = || host_call(services, api, "rlm.answer", json!({ "target": name }));
  let answer_after = |request, data| async move {
    host_call(services, api, request, data).await?;
    answer().await
  };
  let ordinal = attempt.ordinal;
  attempt.session_id = None;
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
  let mut state = found;
  let mut published = None;
  loop {
    let status = match attempt.observe(&state) {
      Ok(Some(status)) => status,
      Ok(None) => return Ok(Ok(state)),
      Err(error) => return Ok(Err(error)),
    };
    if published != Some(status) {
      let session_id = attempt.session_id.clone();
      update_run(api, cx, move |run| {
        run.update_agent(ordinal, status, session_id)?;
        Ok(())
      })
      .await?;
      published = Some(status);
    }
    if let Some(error) = aborted(cx) {
      return Err(error);
    }
    state = match answer_after(
      "rlm.collect",
      json!({
        "targets": [name],
        "timeout_ms": COLLECT_WAIT_MS,
        "ignore_messages": true
      }),
    )
    .await
    {
      Ok(state) => state,
      Err(error) => return Ok(Err(AgentFailure::Host(error))),
    };
  }
}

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
  if status == "done" && failure.is_none() {
    let answer = state
      .get("answer")
      .and_then(Value::as_str)
      .map(str::to_owned)
      .ok_or(AgentFailure::NoAnswer);
    return Ok(ChildEnd::Settled(answer));
  }
  if status == "cancelled" && failure.is_none() {
    return Ok(ChildEnd::Settled(Err(AgentFailure::Cancelled {
      error: error(status).to_string(),
    })));
  }
  let interrupted = matches!(
    failure,
    Some(ChildFailure::Interrupted | ChildFailure::WorkerExited | ChildFailure::Undelivered)
  );
  if interrupted {
    Ok(ChildEnd::Interrupted(error(status)))
  } else {
    Ok(ChildEnd::Settled(Err(error(status))))
  }
}

#[cfg(test)]
#[path = "globals_tests.rs"]
mod tests;

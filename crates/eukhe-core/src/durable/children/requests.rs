use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail};
use eukhe_ai::auth::AuthOperationOptions;
use eukhe_bend::rules::agent_tree::{self, Action, View};
use eukhe_bend::rules::worker::GateKind;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::{CommitListener, DocumentWatch, SessionResult, Tx};
use eukhe_durable::types::{
  CommitChange, CommitPublication, ConversationId, DocumentObserverExt, InputSubmission,
  SubmissionState, TaskId, TaskStatus, ROOT_CONVERSATION_ID,
};
use futures::FutureExt;
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::host::{RlmChildDeleteRequest, RlmChildListing, RlmChildVerdict, RlmSubagentHost};
use super::notice::DELETED_BY_PARENT;
use super::progress::{tx_note, utf16_length, NoteOutcome, RLM_PROGRESS_NOTE_MAX_LENGTH};
use super::registry::{
  read_answer, read_children, resolve, tx_update_row, ChildDeletion, ChildRow, ChildrenState,
  HandbackOutcome, CHILDREN_DOC,
};
use super::task::report_request_id;
use super::wire::{RlmChildResult, RlmDeleteSubagentResult, RlmSubagentActivity, RlmSubagentEntry};
use super::work_list::Stopped;
use super::worker_queue;
use super::Children;
use crate::durable::deps::{HostCall, HostCallHandler, HostRequestRegistry};
use crate::durable::rlm::optional;
use crate::kernel::cancellation::AbortSignal;
use crate::kernel::rlm_runtime::{
  ranked_models, DEFAULT_RLM_MODEL_SEARCH_LIMIT, MAX_RLM_MODEL_SEARCH_LIMIT,
};

pub(super) fn register(registry: &HostRequestRegistry, children: &Arc<Children>) {
  fn handler<F>(children: &Arc<Children>, run: fn(Arc<Children>, HostCall) -> F) -> HostCallHandler
  where
    F: Future<Output = anyhow::Result<Value>> + Send + 'static,
  {
    let children = Arc::clone(children);
    Arc::new(move |call| run(Arc::clone(&children), call).boxed())
  }

  async fn spawning<F>(
    children: Arc<Children>,
    call: HostCall,
    operation: &'static str,
    run: fn(Arc<Children>, HostCall) -> F,
  ) -> anyhow::Result<Value>
  where
    F: Future<Output = anyhow::Result<Value>>,
  {
    children.pause.gate(GateKind::Spawn, &cx()).await?;
    let api = call.call.clone();
    let spawned = run(Arc::clone(&children), call).await;
    if let Err(error) = &spawned {
      super::spawn::show_spawn_failure(&children, api, operation, error).await;
    }
    spawned
  }

  registry.register("rlm.find_models", handler(children, find_models));
  registry.register("rlm.progress.note", handler(children, progress_note));
  registry.register("rlm.items", handler(children, items));
  registry.register(
    "rlm.run",
    handler(children, |children, call| {
      spawning(children, call, "rlm.spawn", super::spawn::run)
    }),
  );
  registry.register(
    "rlm.split",
    handler(children, |children, call| {
      spawning(children, call, "rlm.split", super::spawn::split)
    }),
  );
  registry.register(
    "rlm.tree_facts",
    handler(children, super::spawn::tree_facts),
  );
  registry.register("rlm.list_subagents", handler(children, list_subagents));
  registry.register("rlm.delete_subagent", handler(children, delete_subagent));
  registry.register("rlm.collect", handler(children, collect));
  registry.register("rlm.answer", handler(children, answer));
  registry.register("rlm.rename", handler(children, super::rename::rename));
}

pub(super) fn cx() -> Context {
  BACKGROUND_CONTEXT.clone()
}

pub(super) fn trimmed(value: &Value) -> Option<&str> {
  value
    .as_str()
    .map(str::trim)
    .filter(|text| !text.is_empty())
}

fn target<'a>(call: &'a HostCall, operation: &str) -> anyhow::Result<&'a str> {
  call
    .data
    .get("target")
    .and_then(trimmed)
    .ok_or_else(|| anyhow!("{operation} target must be a non-empty string"))
}

pub(super) fn list_argument(
  value: Option<&Value>,
  invalid: impl FnOnce() -> anyhow::Error,
) -> anyhow::Result<&[Value]> {
  Ok(optional(value, Value::as_array, invalid)?.map_or_default(Vec::as_slice))
}

pub(super) fn optional_count(
  value: Option<&Value>,
  operation: &str,
  key: &str,
) -> anyhow::Result<Option<u64>> {
  optional(value, Value::as_u64, || {
    anyhow!("{operation} {key} must be a non-negative integer")
  })
}

pub(super) async fn watch_children(
  harness: &Harness,
  conversation_id: ConversationId,
) -> SessionResult<(Arc<Notify>, Option<DocumentWatch>)> {
  let changed = Arc::new(Notify::new());
  let watch = harness
    .watch_doc(&CHILDREN_DOC, conversation_id, &cx())
    .await?;
  if let Some(watch) = &watch {
    let changed = Arc::clone(&changed);
    watch.start(Arc::new(move |_value, _ops, _cx| {
      changed.notify_one();
      futures::future::ready(Ok(())).boxed()
    }))?;
  }
  Ok((changed, watch))
}

pub(super) fn conversation_of(call: &HostCall) -> ConversationId {
  call
    .call
    .as_ref()
    .map_or(ROOT_CONVERSATION_ID, |api| api.conversation_id())
}

#[expect(
  clippy::cast_precision_loss,
  reason = "epoch milliseconds stay below 2^53"
)]
pub(super) fn now_ms() -> f64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

#[expect(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "a non-negative whole number of milliseconds"
)]
pub(super) fn whole_ms(value: f64) -> u64 {
  value.max(0.0) as u64
}

pub(super) async fn commit<T, F, Fut>(
  harness: &Harness,
  conversation_id: ConversationId,
  change: F,
) -> anyhow::Result<T>
where
  T: Send + 'static,
  F: FnOnce(Tx) -> Fut + Send + 'static,
  Fut: Future<Output = SessionResult<T>> + Send + 'static,
{
  let conversation = harness
    .conversation(conversation_id, &cx())
    .await?
    .ok_or_else(|| anyhow!("Conversation {conversation_id} does not exist"))?;
  Ok(conversation.commit(change, &cx()).await?)
}

fn row_of(state: &ChildrenState, task_id: TaskId) -> Option<&ChildRow> {
  state.children.get(&task_id.to_string())
}

async fn find_models(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  let data = &call.data;
  let Some(query) = data.get("query").and_then(Value::as_str) else {
    bail!("rlm.find_models query must be a string");
  };
  let limit = optional(
    data.get("limit"),
    |value| {
      value
        .as_u64()
        .filter(|limit| (1..=MAX_RLM_MODEL_SEARCH_LIMIT as u64).contains(limit))
    },
    || anyhow!("rlm.find_models limit must be an integer from 1 to {MAX_RLM_MODEL_SEARCH_LIMIT}"),
  )?
  .unwrap_or(DEFAULT_RLM_MODEL_SEARCH_LIMIT as u64);
  let available = children
    .models
    .get_available(None, AuthOperationOptions::default())
    .await
    .map_err(|error| anyhow!("{error}"))?;
  let limit = usize::try_from(limit)?;
  Ok(json!({
      "models": ranked_models(
          query,
          available.iter().map(|model| (
              model.provider.as_str(),
              model.id.as_ref(),
              model.name.as_ref(),
          )),
          limit,
      )
  }))
}

async fn progress_note(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  let Some(message) = call.data.get("message").and_then(trimmed) else {
    bail!("rlm.progress.note message must be a non-empty string");
  };
  if utf16_length(message) > RLM_PROGRESS_NOTE_MAX_LENGTH {
    bail!("rlm.progress.note message must be at most {RLM_PROGRESS_NOTE_MAX_LENGTH} characters");
  }
  let harness = children.harness.require()?;
  let conversation_id = conversation_of(&call);
  let now = now_ms();
  let noted = message.to_owned();
  let outcome = commit(&harness, conversation_id, move |tx| async move {
    tx_note(&tx, conversation_id, &noted, now).await
  })
  .await?;
  Ok(match outcome {
    NoteOutcome::Accepted => {
      if let Some(sink) = &children.progress_note {
        sink(message, now);
      }
      json!({ "accepted": true })
    }
    NoteOutcome::Throttled { retry_after_ms } => json!({
        "accepted": false,
        "retry_after_ms": retry_after_ms
    }),
  })
}

async fn items(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  let marks = super::work_list::marks(&call.data)?;
  let harness = children.harness.require()?;
  let conversation_id = conversation_of(&call);
  let accounted = commit(&harness, conversation_id, move |tx| async move {
    super::work_list::tx_account(&tx, conversation_id, marks).await
  })
  .await?;
  Ok(json!({ "accounted": accounted }))
}

pub(super) fn entry(
  row: &ChildRow,
  listing: Option<&RlmChildListing>,
  now: f64,
) -> RlmSubagentEntry {
  let running = !row.status.is_terminal();
  let activity = running.then(|| RlmSubagentActivity {
    kind: listing
      .and_then(|listing| listing.activity)
      .map_or("executing", |kind| kind.as_str()),
    tool_name: listing.and_then(|listing| listing.tool_name.clone()),
  });
  RlmSubagentEntry {
    rlm_child_id: row.rlm_child_id.clone(),
    active_session_id: row.active_session_id.clone(),
    session_id: Some(row.session_id.clone()),
    session_name: row.session_name.clone(),
    session_dir: row.session_dir.clone().unwrap_or_default(),
    status: row.status.roster_status(),
    activity,
    tool_use_count: listing.and_then(|listing| listing.tool_use_count),
    duration_ms: Some(whole_ms(now - row.started_at)),
    answer_preview: row.answer_preview.clone(),
    replied_since_task: None,
    progress_note: listing.and_then(|listing| listing.progress_note.clone()),
    label: (!row.label.is_empty()).then(|| row.label.clone()),
    last_activity_at: Some(
      listing
        .and_then(|listing| listing.last_activity_at)
        .unwrap_or_else(|| whole_ms(row.started_at)),
    ),
    activity_stale_ms: None,
    handback: row.handback.as_ref().map(HandbackOutcome::text),
    items_left: row.stopped.as_ref().map(Stopped::summary),
  }
}

async fn list_subagents(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  let harness = children.harness.require()?;
  let state = read_children(&harness, conversation_of(&call), &cx()).await?;
  let listings = children.services.host.list().await?;
  let now = now_ms();
  let subagents: Vec<RlmSubagentEntry> = state
    .live()
    .map(|row| {
      let listing = listings
        .iter()
        .find(|listing| listing.session_id == row.session_id);
      let mut entry = entry(row, listing, now);
      if listing.is_none() {
        entry.active_session_id = entry.active_session_id.map(|_| row.session_id.clone());
      }
      entry
    })
    .collect();
  Ok(json!({ "subagents": subagents }))
}

fn missing(target: &str, kind: &str) -> anyhow::Error {
  anyhow!("No direct RLM {kind} matches \"{target}\" in the current parent session")
}

async fn delete_subagent(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  let target = target(&call, "rlm.delete_subagent")?;
  let harness = children.harness.require()?;
  let result = delete_child_row(
    &harness,
    children.services.host.as_ref(),
    conversation_of(&call),
    target,
    &cx(),
  )
  .await?;
  Ok(serde_json::to_value(&result)?)
}

pub(super) async fn delete_child_row(
  harness: &Harness,
  host: &dyn RlmSubagentHost,
  conversation_id: ConversationId,
  target: &str,
  cx: &Context,
) -> anyhow::Result<RlmDeleteSubagentResult> {
  let state = read_children(harness, conversation_id, cx).await?;
  let row = state
    .select(target, "subagent")?
    .ok_or_else(|| missing(target, "subagent"))?;
  let task_id = row.task_id();
  if !row.settled {
    commit(harness, conversation_id, move |tx| async move {
      tx_update_row(&tx, conversation_id, task_id, |row| {
        row.deletion = Some(ChildDeletion::Requested);
      })
      .await
      .map(drop)
    })
    .await?;
    abort_tasks(harness, &[row.live_task()], cx).await?;
  }
  host
    .delete(RlmChildDeleteRequest {
      idempotency_key: format!("rlm:{task_id}:delete"),
      session_id: row.session_id.clone(),
      rlm_child_id: row.rlm_child_id.clone(),
    })
    .await
    .map_err(|error| error.context(format!("kill RLM child \"{target}\"")))?;
  let deleted = {
    let worker_name = row.worker.then(|| row.session_name.clone());
    let worker_task = worker_name
      .as_ref()
      .and_then(|_| harness.task_definition(super::task::CHILD_TASK_KIND))
      .map(|task| task.as_definition_ref());
    commit(harness, conversation_id, move |tx| async move {
      if let Some(name) = &worker_name {
        worker_queue::retarget_deleted(&tx, conversation_id, name).await?;
      }
      let row = tx_update_row(&tx, conversation_id, task_id, |row| {
        row.mark_deleted(DELETED_BY_PARENT);
      })
      .await?;
      if row.worker {
        if let Some(task) = &worker_task {
          worker_queue::dispatch_after_worker(&tx, conversation_id, task).await?;
        }
      }
      Ok(row)
    })
    .await?
  };
  Ok(RlmDeleteSubagentResult {
    subagent: entry(&deleted, None, now_ms()),
    outcome: Some("deleted"),
  })
}

fn collect_result(row: &ChildRow, now: f64) -> RlmChildResult {
  let (status, settled, error) = if row.is_deleted() {
    (
      "cancelled",
      true,
      Some(row.error.as_deref().unwrap_or(DELETED_BY_PARENT)),
    )
  } else {
    (
      row.status.collect_status(),
      row.status.is_terminal(),
      row.error.as_deref(),
    )
  };
  RlmChildResult {
    rlm_child_id: row.rlm_child_id.clone(),
    session_name: Some(row.session_name.clone()),
    session_dir: row.session_dir.clone(),
    status,
    settled,
    answer_preview: row.answer_preview.clone(),
    error: error.map(str::to_owned),
    duration_ms: Some(whole_ms(now - row.started_at)),
    tool_use_count: None,
    replied_since_task: None,
    handback: row.handback.as_ref().map(HandbackOutcome::text),
    acceptance: row.acceptance.as_ref().map(RlmChildVerdict::summary),
    items_left: row.stopped.as_ref().map(Stopped::summary),
  }
}

async fn collect(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  let targets = list_argument(call.data.get("targets"), || {
    anyhow!("rlm.collect targets must be an array of child ids or names")
  })?
  .iter()
  .map(|item| trimmed(item).ok_or_else(|| anyhow!("rlm.collect targets must be non-empty strings")))
  .collect::<anyhow::Result<Vec<_>>>()?;
  let requested = Duration::from_millis(
    optional_count(call.data.get("timeout_ms"), "rlm.collect", "timeout_ms")?.unwrap_or_default(),
  );
  let messages = if optional(call.data.get("ignore_messages"), Value::as_bool, || {
    anyhow!("rlm.collect ignore_messages must be a bool")
  })?
  .unwrap_or(false)
  {
    Messages::Ignore
  } else {
    Messages::End
  };
  let timeout = requested.min(Duration::from_secs(
    eukhe_bend::rules::wait_any::timeout_secs(None),
  ));
  let harness = children.harness.require()?;
  let conversation_id = conversation_of(&call);
  let state = read_children(&harness, conversation_id, &cx()).await?;
  let mut live: Vec<TaskId> = Vec::new();
  let mut deleted: Vec<TaskId> = Vec::new();
  if targets.is_empty() {
    live.extend(state.live().map(ChildRow::task_id));
  }
  for target in targets {
    let Some(row) = state.select(target, "child")? else {
      let tombstones = state.children.values().filter(|row| row.is_deleted());
      let row = resolve(tombstones, target)
        .selected(target, "child")?
        .ok_or_else(|| missing(target, "child"))?;
      deleted.push(row.task_id());
      continue;
    };
    live.push(row.task_id());
  }
  let deadline = tokio::time::Instant::now() + timeout;
  let mut waited = wait_for_verdicts(
    &harness,
    conversation_id,
    &live,
    deadline,
    call.signal.as_ref(),
    messages,
  )
  .await?;
  if waited == Waited::Stopped {
    if turn_aborted(&harness, &call).await? {
      cancel_waited(&harness, conversation_id, &live).await?;
      bail!("rlm.collect aborted: the turn was cancelled");
    }
    waited = wait_for_verdicts(&harness, conversation_id, &live, deadline, None, messages).await?;
  }
  let state = read_children(&harness, conversation_id, &cx()).await?;
  let rows: Vec<&ChildRow> = live
    .iter()
    .filter_map(|task_id| row_of(&state, *task_id))
    .collect();
  let arrived: Vec<&str> = rows
    .iter()
    .filter(|row| row.unread_result())
    .map(|row| row.rlm_child_id.as_str())
    .collect();
  mark_read(&harness, conversation_id, &call, rows.iter().copied()).await?;
  let now = now_ms();
  let results: Vec<RlmChildResult> = rows
    .iter()
    .copied()
    .chain(
      deleted
        .iter()
        .filter_map(|task_id| row_of(&state, *task_id)),
    )
    .map(|row| collect_result(row, now))
    .collect();
  Ok(match waited {
    Waited::Message => json!({ "results": results, "arrived": arrived, "end": "message" }),
    Waited::Over | Waited::Arrived | Waited::Stopped => {
      json!({ "results": results, "arrived": arrived })
    }
  })
}

async fn mark_read<'a>(
  harness: &Harness,
  conversation_id: ConversationId,
  call: &HostCall,
  rows: impl IntoIterator<Item = &'a ChildRow>,
) -> anyhow::Result<()> {
  if call.call.is_none() {
    return Ok(());
  }
  let task_ids: Vec<TaskId> = rows
    .into_iter()
    .filter(|row| row.unread_result())
    .map(ChildRow::task_id)
    .collect();
  if task_ids.is_empty() {
    return Ok(());
  }
  let queued = commit(harness, conversation_id, move |tx| async move {
    let mut queued = Vec::new();
    for task_id in task_ids {
      let row = tx_update_row(&tx, conversation_id, task_id, |row| row.read = true).await?;
      queued.extend(row.report_submission);
    }
    Ok(queued)
  })
  .await?;
  for submission in queued {
    harness
      .abort_submission(submission, Some(conversation_id), &cx())
      .await?;
  }
  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Messages {
  End,
  Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waited {
  Over,
  Arrived,
  Message,
  Stopped,
}

async fn wait_for_verdicts(
  harness: &Harness,
  conversation_id: ConversationId,
  task_ids: &[TaskId],
  deadline: tokio::time::Instant,
  stop: Option<&AbortSignal>,
  messages: Messages,
) -> anyhow::Result<Waited> {
  if task_ids.is_empty() || tokio::time::Instant::now() >= deadline {
    return Ok(Waited::Over);
  }
  let (changed, watch) = watch_children(harness, conversation_id).await?;
  let inputs = {
    let changed = Arc::clone(&changed);
    let listener: CommitListener = Arc::new(move |publication, _| {
      if moves_inputs(publication, conversation_id) {
        changed.notify_one();
      }
    });
    harness.subscribe_commits(listener)?
  };
  let outcome = async {
    loop {
      let state = read_children(harness, conversation_id, &cx()).await?;
      let mut pending = None;
      let mut arrived: u64 = 0;
      for task_id in task_ids {
        let row = row_of(&state, *task_id);
        let running = row.is_some_and(|row| !row.status.is_terminal());
        let live = row.map_or(*task_id, ChildRow::live_task);
        let ended = harness
          .get_task(live, &cx())
          .await?
          .is_none_or(|record| record.state.status() == TaskStatus::Terminal);
        if running && !ended {
          pending.get_or_insert(live);
        } else if row.is_some_and(ChildRow::unread_result) {
          arrived += 1;
        }
      }
      let Some(task_id) = pending else {
        return anyhow::Ok(Waited::Over);
      };
      let message = match messages {
        Messages::Ignore => false,
        Messages::End => message_queued(harness, conversation_id).await?,
      };
      let view = View {
        message,
        arrived,
        own_work: false,
      };
      match agent_tree::next(view) {
        Action::ReadMessage => return Ok(Waited::Message),
        Action::Integrate => return Ok(Waited::Arrived),
        Action::WorkOwn | Action::Wait => {}
      }
      let woke = tokio::time::timeout_at(deadline, async {
        tokio::select! {
            () = changed.notified() => Ok(None),
            ended = harness.wait_for_task(task_id, &cx()) => ended.map(|_| None),
            () = stopped(stop) => Ok(Some(Waited::Stopped)),
        }
      })
      .await;
      let Ok(woke) = woke else {
        return Ok(Waited::Over);
      };
      let Some(waited) = woke? else {
        continue;
      };
      return Ok(waited);
    }
  }
  .await;
  inputs.unsubscribe();
  if let Some(watch) = watch {
    watch.stop().await;
  }
  outcome
}

fn moves_inputs(publication: &CommitPublication, conversation_id: ConversationId) -> bool {
  publication.changes.iter().any(|change| match change {
    CommitChange::Submission(record) => record.conversation_id == conversation_id,
    CommitChange::Conversation(_)
    | CommitChange::Entry(_)
    | CommitChange::Task(_)
    | CommitChange::Document(_) => false,
  })
}

async fn message_queued(
  harness: &Harness,
  conversation_id: ConversationId,
) -> anyhow::Result<bool> {
  let inspection = harness.inspect(&cx()).await?;
  Ok(inspection.submissions.iter().any(|submission| {
    submission.conversation_id == conversation_id
      && matches!(
        submission.state,
        SubmissionState::Input(InputSubmission::Queued)
      )
      && !submission.request_id.as_deref().is_some_and(is_report)
  }))
}

fn is_report(request_id: &str) -> bool {
  request_id
    .strip_prefix("rlm:")
    .and_then(|rest| rest.split_once(":report:"))
    .and_then(|(task, ordinal)| task.parse::<u64>().ok().zip(ordinal.parse::<u32>().ok()))
    .is_some_and(|(task, ordinal)| {
      report_request_id(TaskId::from_number(task), ordinal) == request_id
    })
}

async fn stopped(stop: Option<&AbortSignal>) {
  match stop {
    Some(stop) => stop.cancelled().await,
    None => std::future::pending().await,
  }
}

async fn turn_aborted(harness: &Harness, call: &HostCall) -> anyhow::Result<bool> {
  let Some(api) = &call.call else {
    return Ok(false);
  };
  let record = harness.get_task(api.task_id(), &cx()).await?;
  Ok(record.is_some_and(|record| record.abort_requested && record.abort_reason.is_none()))
}

async fn cancel_waited(
  harness: &Harness,
  conversation_id: ConversationId,
  task_ids: &[TaskId],
) -> anyhow::Result<()> {
  let state = read_children(harness, conversation_id, &cx()).await?;
  let running: Vec<TaskId> = task_ids
    .iter()
    .filter_map(|task_id| row_of(&state, *task_id))
    .filter(|row| !row.settled && !row.status.is_terminal())
    .map(ChildRow::live_task)
    .collect();
  Ok(abort_tasks(harness, &running, &cx()).await?)
}

pub(super) async fn abort_tasks(
  harness: &Harness,
  task_ids: &[TaskId],
  cx: &Context,
) -> SessionResult<()> {
  for &task_id in task_ids {
    harness.abort_task(task_id, cx).await?;
  }
  for &task_id in task_ids {
    harness.wait_for_task(task_id, cx).await?;
  }
  Ok(())
}

async fn answer(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
  let target = target(&call, "rlm.answer")?;
  let harness = children.harness.require()?;
  let conversation_id = conversation_of(&call);
  let state = read_children(&harness, conversation_id, &cx()).await?;
  let row = state
    .select(target, "child")?
    .ok_or_else(|| missing(target, "child"))?;
  let answer = read_answer(&harness, conversation_id, row, &cx()).await?;
  mark_read(&harness, conversation_id, &call, [row]).await?;
  let scoped = row
    .handback
    .as_ref()
    .and_then(HandbackOutcome::integrated)
    .map(|result| &result.handback);
  Ok(json!({
      "status": row.status.collect_status(),
      "settled": row.status.is_terminal(),
      "sessionId": row.session_id,
      "answer": answer,
      "error": row.error,
      "failure": row.failure,
      "scopedHandback": scoped,
      "patch": row.patch,
  }))
}

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_chord::delta::{Op, Seg};
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_types::pi_ai::{AssistantContentBlock, AssistantMessage, Message, Usage};
use futures::future::{BoxFuture, FutureExt};
use indexmap::IndexMap;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::harness::live::progress::{Deliver, ProgressChange, StopWatch};
use crate::harness::live::{
  CompactionStatus, LiveGeneration, NestedToolSlot, SlotProgress, ToolSlot, ToolSlotStatus,
};
use crate::harness::mount::ViewObserver;
use crate::harness::tool::NESTED_RESULT_DOC;
use crate::harness::types::{
  AgentState, CompactionReason, NestedToolExecutionResult, ToolDiagnostic,
};
use crate::harness::usage::UsageState;
use crate::harness::util::scan_all;
use crate::harness::view::ConversationView;
use crate::harness::Harness;
use crate::session::{
  CommittedWatch, ObservedValue, Ops, SessionError, SessionResult, WatchEnd, WatchListenerError,
};
use crate::types::{
  AnyTaskRecord, CommitChange, CommitPublication, ConversationId, DocumentCommitChange, EntryId,
  EntryRecord, Storage, SubmissionId, SubmissionRecord, TaskId, TaskOutcome, TaskQuery, TaskStatus,
};

const GENERATION_KIND: &str = "pi.generation";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PathSegment {
  Key(String),
  Index(usize),
}

impl From<&Seg> for PathSegment {
  fn from(segment: &Seg) -> Self {
    match segment {
      Seg::Key(key) => Self::Key(key.to_string()),
      Seg::Index(index) => Self::Index(*index),
    }
  }
}

#[expect(
  clippy::large_enum_variant,
  reason = "changes move once into their event; boxing would allocate per change"
)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "type",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum MessageChange {
  TextStart {
    content_index: usize,
    block: AssistantContentBlock,
  },
  ThinkingStart {
    content_index: usize,
    block: AssistantContentBlock,
  },
  #[serde(rename = "toolcall_start")]
  ToolcallStart {
    content_index: usize,
    block: AssistantContentBlock,
  },
  TextDelta {
    content_index: usize,
    delta: String,
  },
  ThinkingDelta {
    content_index: usize,
    delta: String,
  },
  #[serde(rename = "toolcall_delta")]
  ToolcallDelta {
    content_index: usize,
    path: Vec<PathSegment>,
    delta: String,
  },
  Block {
    content_index: usize,
    block: AssistantContentBlock,
  },
  Message {
    message: AssistantMessage,
  },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedItem {
  pub id: SubmissionId,
  pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRun {
  pub inputs: Vec<SubmissionId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotEvent {
  pub entries: Vec<Arc<EntryRecord>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub run: Option<SnapshotRun>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub generation: Option<LiveGeneration>,
  pub tools: Vec<ToolSlot>,
  #[serde(rename = "nestedTools")]
  pub nested_tools: Vec<NestedToolSlot>,
  pub compactions: Vec<CompactionStatus>,
  pub inbox: Vec<QueuedItem>,
  pub agent: AgentState,
  pub usage: UsageState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ToolOutputUpdate {
  Set {
    set: String,
  },
  #[serde(rename_all = "camelCase")]
  Window {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trim_start: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    append: Option<String>,
  },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolEventCall {
  pub tool_call_id: String,
  pub tool_name: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub task_id: Option<TaskId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub parent_tool_call_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub parent_task_id: Option<TaskId>,
}

#[expect(
  clippy::large_enum_variant,
  reason = "events move once into their batch; boxing would allocate per event"
)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "type",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum AgentEvent {
  Snapshot(SnapshotEvent),
  RunStart {
    inputs: Vec<SubmissionId>,
  },
  RunEnd {
    inputs: Vec<SubmissionId>,
  },
  TurnStart,
  TurnEnd,
  MessageStart {
    message: Message,
  },
  MessageUpdate {
    usage: Usage,
    changes: Vec<MessageChange>,
  },
  MessageEnd {
    entry: Arc<EntryRecord>,
  },
  ToolExecutionStart {
    #[serde(flatten)]
    call: ToolEventCall,
    args: JsonValue,
  },
  ToolExecutionUpdate {
    #[serde(flatten)]
    call: ToolEventCall,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output: Option<ToolOutputUpdate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    details: Option<JsonValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diagnostics: Option<Vec<ToolDiagnostic>>,
  },
  ToolExecutionEnd {
    #[serde(flatten)]
    call: ToolEventCall,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry: Option<Arc<EntryRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<NestedToolExecutionResult>,
  },
  InboxUpdate {
    items: Vec<QueuedItem>,
  },
  Submission {
    record: SubmissionRecord,
  },
  AutoRetryStart {
    attempt: u64,
    at: f64,
    error_message: String,
  },
  AutoRetryEnd {
    attempt: u64,
  },
  DeferredPoll {
    poll_at: f64,
  },
  EntryAppended {
    entry: Arc<EntryRecord>,
  },
  AgentChanged {
    agent: AgentState,
  },
  UsageChanged {
    usage: UsageState,
  },
  TaskFailed {
    task_id: TaskId,
    kind: String,
    message: String,
  },
  CompactionStart {
    task_id: TaskId,
    reason: CompactionReason,
    blocking: bool,
  },
  CompactionEnd {
    task_id: TaskId,
    reason: CompactionReason,
  },
}

impl AgentEvent {
  #[must_use]
  pub fn kind(&self) -> &'static str {
    match self {
      Self::Snapshot(_) => "snapshot",
      Self::RunStart { .. } => "run_start",
      Self::RunEnd { .. } => "run_end",
      Self::TurnStart => "turn_start",
      Self::TurnEnd => "turn_end",
      Self::MessageStart { .. } => "message_start",
      Self::MessageUpdate { .. } => "message_update",
      Self::MessageEnd { .. } => "message_end",
      Self::ToolExecutionStart { .. } => "tool_execution_start",
      Self::ToolExecutionUpdate { .. } => "tool_execution_update",
      Self::ToolExecutionEnd { .. } => "tool_execution_end",
      Self::InboxUpdate { .. } => "inbox_update",
      Self::Submission { .. } => "submission",
      Self::AutoRetryStart { .. } => "auto_retry_start",
      Self::AutoRetryEnd { .. } => "auto_retry_end",
      Self::DeferredPoll { .. } => "deferred_poll",
      Self::EntryAppended { .. } => "entry_appended",
      Self::AgentChanged { .. } => "agent_changed",
      Self::UsageChanged { .. } => "usage_changed",
      Self::TaskFailed { .. } => "task_failed",
      Self::CompactionStart { .. } => "compaction_start",
      Self::CompactionEnd { .. } => "compaction_end",
    }
  }
}

pub type AgentEventBatch = Arc<[AgentEvent]>;

impl ObservedValue for AgentEventBatch {
  fn is_retirement(&self) -> bool {
    false
  }

  fn to_json(&self) -> JsonValue {
    eukhe_chord::json::to_json(&**self).expect("agent events are JSON")
  }
}

pub type AgentEventListener = Arc<
  dyn Fn(AgentEventBatch, Context) -> BoxFuture<'static, Result<(), WatchListenerError>>
    + Send
    + Sync,
>;

#[derive(Debug, Clone)]
pub struct AgentEventStream {
  snapshot: SnapshotEvent,
  watch: CommittedWatch<AgentEventBatch>,
}

impl AgentEventStream {
  #[must_use]
  pub fn snapshot(&self) -> &SnapshotEvent {
    &self.snapshot
  }

  /// # Errors
  pub fn start(&self, listener: AgentEventListener) -> SessionResult<()> {
    self
      .watch
      .start(Arc::new(move |events, _ops, cx| listener(events, cx)))
  }

  pub fn stop(&self) -> impl Future<Output = WatchEnd> + Send + 'static {
    self.watch.stop()
  }

  pub fn delivered(&self) -> impl Future<Output = ()> + Send + 'static {
    self.watch.delivered()
  }

  pub fn closed(&self) -> impl Future<Output = WatchEnd> + Send + 'static {
    self.watch.closed()
  }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn decode<T: DeserializeOwned>(json: &JsonValue) -> T {
  from_json(json).expect("committed built-in documents decode")
}

fn get<'a>(value: Option<&'a JsonValue>, key: &str) -> Option<&'a JsonValue> {
  value.and_then(|value| value.get(key))
}

fn same(left: Option<&JsonValue>, right: Option<&JsonValue>) -> bool {
  match (left, right) {
    (Some(left), Some(right)) => left.strict_equals(right),
    (None, None) => true,
    (Some(_), None) | (None, Some(_)) => false,
  }
}

struct Parts<'a> {
  live: Option<&'a JsonValue>,
  inbox: Option<&'a JsonValue>,
  agent: Option<&'a JsonValue>,
  usage: Option<&'a JsonValue>,
}

impl<'a> Parts<'a> {
  fn of(view: &'a ConversationView) -> Self {
    Self {
      live: view.doc("pi.live"),
      inbox: view.doc("pi.inbox"),
      agent: view.doc("pi.agent"),
      usage: view.doc("pi.usage"),
    }
  }

  fn live(&self, key: &str) -> Option<&'a JsonValue> {
    get(self.live, key)
  }

  fn slots(&self) -> &'a [JsonValue] {
    self.list("tools")
  }

  fn nested(&self) -> &'a [JsonValue] {
    self.list("nestedTools")
  }

  fn list(&self, key: &str) -> &'a [JsonValue] {
    self
      .live(key)
      .and_then(JsonValue::as_array)
      .unwrap_or_default()
  }

  fn compactions(&self) -> &'a [JsonValue] {
    self.list("compactions")
  }
}

struct ProgressFields<'a> {
  output: &'a mut Option<String>,
  dropped_bytes: &'a mut Option<u64>,
  dropped_lines: &'a mut Option<u64>,
  details: &'a mut Option<JsonValue>,
  diagnostics: &'a mut Option<Vec<ToolDiagnostic>>,
}

trait ProgressSlot {
  fn task_id(&self) -> Option<TaskId>;
  fn status(&self) -> ToolSlotStatus;
  fn progress_fields(&mut self) -> ProgressFields<'_>;
}

impl ProgressSlot for ToolSlot {
  fn task_id(&self) -> Option<TaskId> {
    self.task_id
  }

  fn status(&self) -> ToolSlotStatus {
    self.status
  }

  fn progress_fields(&mut self) -> ProgressFields<'_> {
    ProgressFields {
      output: &mut self.output,
      dropped_bytes: &mut self.dropped_bytes,
      dropped_lines: &mut self.dropped_lines,
      details: &mut self.details,
      diagnostics: &mut self.diagnostics,
    }
  }
}

impl ProgressSlot for NestedToolSlot {
  fn task_id(&self) -> Option<TaskId> {
    Some(self.task_id)
  }

  fn status(&self) -> ToolSlotStatus {
    self.status
  }

  fn progress_fields(&mut self) -> ProgressFields<'_> {
    ProgressFields {
      output: &mut self.output,
      dropped_bytes: &mut self.dropped_bytes,
      dropped_lines: &mut self.dropped_lines,
      details: &mut self.details,
      diagnostics: &mut self.diagnostics,
    }
  }
}

fn overlay_progress<Slot: ProgressSlot>(
  slots: &mut [Slot],
  progress: &HashMap<TaskId, SlotProgress>,
) {
  for slot in slots {
    let running = slot
      .task_id()
      .filter(|_| slot.status() == ToolSlotStatus::Running);
    if let Some(progress) = running.and_then(|task_id| progress.get(&task_id)) {
      let ProgressFields {
        output,
        dropped_bytes,
        dropped_lines,
        details,
        diagnostics,
      } = slot.progress_fields();
      output.clone_from(&progress.output);
      *dropped_bytes = progress.dropped_bytes;
      *dropped_lines = progress.dropped_lines;
      details.clone_from(&progress.details);
      diagnostics.clone_from(&progress.diagnostics);
    }
  }
}

fn snapshot_of(current: &Current) -> SnapshotEvent {
  let parts = Parts::of(&current.view);
  let mut tools: Vec<ToolSlot> = parts.live("tools").map_or_default(decode);
  let mut nested_tools: Vec<NestedToolSlot> = parts.live("nestedTools").map_or_default(decode);
  overlay_progress(&mut tools, &current.progress);
  overlay_progress(&mut nested_tools, &current.progress);
  SnapshotEvent {
    entries: current.view.entries().to_vec(),
    run: parts.live("run").map(|run| SnapshotRun {
      inputs: decode(&run["inputs"]),
    }),
    generation: parts.live("generation").map(decode),
    tools,
    nested_tools,
    compactions: parts.live("compactions").map_or_default(decode),
    inbox: queued(parts.inbox),
    agent: parts.agent.map_or_default(decode),
    usage: parts.usage.map_or_default(decode),
  }
}

fn running_slot(view: &ConversationView, task_id: TaskId) -> Option<&JsonValue> {
  let parts = Parts::of(view);
  parts.slots().iter().chain(parts.nested()).find(|slot| {
    slot.get("taskId").and_then(JsonValue::as_u64) == Some(task_id.get())
      && is_status(Some(slot), "running")
  })
}

fn queued(inbox: Option<&JsonValue>) -> Vec<QueuedItem> {
  get(inbox, "items")
    .and_then(JsonValue::as_array)
    .unwrap_or_default()
    .iter()
    .map(|item| QueuedItem {
      id: decode(&item["id"]),
      mode: item["mode"].as_str().unwrap_or_default().to_owned(),
    })
    .collect()
}

struct Current {
  view: ConversationView,
  progress: HashMap<TaskId, SlotProgress>,
}

#[derive(Clone)]
struct EventsObserver {
  conversation_id: ConversationId,
  watch: CommittedWatch<AgentEventBatch>,
  current: Arc<Mutex<Current>>,
  order: Arc<Mutex<()>>,
  held: Arc<Mutex<HashSet<TaskId>>>,
  snapshot: SnapshotEvent,
}

impl ViewObserver<ConversationView> for EventsObserver {
  fn publication(
    &self,
    before: &ConversationView,
    after: &ConversationView,
    ops: &Ops,
    publication: &CommitPublication,
    cx: &Context,
  ) {
    let _order = lock(&self.order);
    {
      let mut current = lock(&self.current);
      current.view = after.clone();
      current
        .progress
        .retain(|task_id, _| running_slot(after, *task_id).is_some());
    }
    let events = {
      let mut held = lock(&self.held);
      translate(
        self.conversation_id,
        before,
        after,
        ops,
        publication,
        &mut held,
      )
    };
    if !events.is_empty() {
      self
        .watch
        .advance(Arc::from(events), Arc::from(Vec::new()), cx.clone());
    }
  }

  fn close_session(&self, failure: Option<Arc<SessionError>>) {
    self.watch.close_session(failure);
  }
}

#[must_use = "the stream is attached only when the future runs"]
pub fn watch_events(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> BoxFuture<'static, SessionResult<AgentEventStream>> {
  let scan_cx = cx.clone();
  let views = harness.core().views();
  let live = harness.core().live_progress().clone();
  let report: Arc<dyn Fn(SessionError) + Send + Sync> = {
    let views = views.clone();
    Arc::new(move |error| views.report(error))
  };
  let attached = views.attach(
    conversation_id,
    Box::new(move |initial, release, storage: Arc<dyn Storage>| {
      async move {
        let query = TaskQuery {
          conversation_id: Some(conversation_id),
          kind: Some(GENERATION_KIND.to_owned()),
          status: Some(TaskStatus::Completing),
          ..TaskQuery::default()
        };
        let storage = &*storage;
        let completing: Vec<AnyTaskRecord> = scan_all(|cursor| {
          let (query, cx) = (query.clone(), &scan_cx);
          async move { Ok(storage.scan_tasks(&query, 100, cursor.as_ref(), cx).await?) }
        })
        .await?;
        let held = completing.iter().map(|record| record.id).collect();
        let current = Arc::new(Mutex::new(Current {
          view: initial,
          progress: HashMap::new(),
        }));
        let replace_current = Arc::clone(&current);
        let stop: Arc<Mutex<Option<StopWatch>>> = Arc::default();
        let stop_on_release = Arc::clone(&stop);
        let watch = CommittedWatch::new(
          Arc::from(Vec::new()),
          Box::new(move || {
            release();
            if let Some(stop) = lock(&stop_on_release).take() {
              stop();
            }
          }),
          report,
          Some(Box::new(move || -> AgentEventBatch {
            Arc::from(vec![AgentEvent::Snapshot(snapshot_of(&lock(
              &replace_current,
            )))])
          })),
        );
        let order: Arc<Mutex<()>> = Arc::default();
        let deliver: Deliver = {
          let (current, order, watch) = (Arc::clone(&current), Arc::clone(&order), watch.clone());
          Arc::new(move |task_id, progress, change| {
            let _order = lock(&order);
            let event = {
              let mut current = lock(&current);
              let Some(slot) = running_slot(&current.view, task_id) else {
                return;
              };
              let event = change.clone().event(slot);
              current.progress.insert(task_id, progress.clone());
              event
            };
            watch.advance(
              Arc::from(vec![event]),
              Arc::from(Vec::new()),
              BACKGROUND_CONTEXT.clone(),
            );
          })
        };
        let (published, stop_watch) = live.watch(conversation_id, deliver);
        *lock(&stop) = Some(stop_watch);
        let snapshot = {
          let mut current = lock(&current);
          for (task_id, progress) in published {
            current.progress.entry(task_id).or_insert(progress);
          }
          snapshot_of(&current)
        };
        Ok(EventsObserver {
          conversation_id,
          watch,
          current,
          order,
          held: Arc::new(Mutex::new(held)),
          snapshot,
        })
      }
      .boxed()
    }),
    cx,
  );
  let signal = cx.abort_signal();
  async move {
    let (observer, _detach) = attached.await?;
    observer.watch.bind_cancellation(signal.as_ref())?;
    Ok(AgentEventStream {
      snapshot: observer.snapshot,
      watch: observer.watch,
    })
  }
  .boxed()
}

fn result_of<'a>(entries: &[&'a Arc<EntryRecord>], call_id: &str) -> Option<&'a Arc<EntryRecord>> {
  entries.iter().copied().find(|entry| {
    matches!(
        entry.model.as_ref().and_then(|model| model.first()),
        Some(Message::ToolResult(result)) if result.tool_call_id == call_id
    )
  })
}

fn str_at<'a>(value: &'a JsonValue, key: &str) -> &'a str {
  value[key].as_str().unwrap_or_default()
}

fn is_status(slot: Option<&JsonValue>, status: &str) -> bool {
  slot.is_some_and(|slot| slot["status"].as_str() == Some(status))
}

fn first_input(run: Option<&JsonValue>) -> Option<&JsonValue> {
  get(run, "inputs").and_then(|inputs| inputs.get_index(0))
}

fn nested_task(slot: &JsonValue) -> TaskId {
  decode(&slot["taskId"])
}

fn call_id(slot: &JsonValue) -> &str {
  str_at(slot, "callId")
}

fn call_of(slot: &JsonValue) -> ToolEventCall {
  ToolEventCall {
    tool_call_id: call_id(slot).to_owned(),
    tool_name: str_at(slot, "name").to_owned(),
    task_id: slot.get("taskId").map(decode),
    parent_tool_call_id: slot
      .get("parentCallId")
      .map(|id| id.as_str().unwrap_or_default().to_owned()),
    parent_task_id: slot.get("parentTaskId").map(decode),
  }
}

impl ProgressChange {
  fn event(self, slot: &JsonValue) -> AgentEvent {
    AgentEvent::ToolExecutionUpdate {
      call: call_of(slot),
      output: self.output,
      details: self.details,
      diagnostics: self.diagnostics,
    }
  }
}

struct ToolEnd<'a> {
  slot: &'a JsonValue,
  entry: Option<&'a Arc<EntryRecord>>,
}

impl ToolEnd<'_> {
  fn event(&self) -> AgentEvent {
    AgentEvent::ToolExecutionEnd {
      call: call_of(self.slot),
      entry: self.entry.cloned(),
      result: None,
    }
  }
}

fn ending_slots<'a>(
  existing: impl Iterator<Item = (&'a JsonValue, Option<&'a JsonValue>)>,
  added: impl Iterator<Item = &'a JsonValue>,
) -> impl Iterator<Item = &'a JsonValue> {
  let done = |slot: &JsonValue| is_status(Some(slot), "done");
  existing
    .filter(move |(previous, current)| !done(previous) && current.is_none_or(done))
    .map(|(previous, current)| current.unwrap_or(previous))
    .chain(added.filter(move |slot| done(slot)))
}

#[expect(
  clippy::too_many_lines,
  reason = "one-to-one port of the TS translation, whose order is the spec's"
)]
fn translate(
  conversation_id: ConversationId,
  before: &ConversationView,
  after: &ConversationView,
  view_ops: &[Op],
  publication: &CommitPublication,
  held: &mut HashSet<TaskId>,
) -> Vec<AgentEvent> {
  let mut entries: Vec<&Arc<EntryRecord>> = Vec::new();
  let mut tasks: IndexMap<TaskId, &AnyTaskRecord> = IndexMap::new();
  let mut submissions: Vec<&SubmissionRecord> = Vec::new();
  let mut nested_results: HashMap<&str, NestedToolExecutionResult> = HashMap::new();
  for change in &publication.changes {
    match change {
      CommitChange::Entry(entry) if entry.conversation_id == conversation_id => {
        entries.push(entry);
      }
      CommitChange::Task(task) if task.conversation_id == conversation_id => {
        tasks.insert(task.id, task);
      }
      CommitChange::Submission(record) if record.conversation_id == conversation_id => {
        submissions.push(record);
      }
      CommitChange::Document(DocumentCommitChange::Document {
        record,
        conversation_id: Some(owner),
        value: Some(value),
        ..
      }) if *owner == conversation_id && record.kind == NESTED_RESULT_DOC.definition().kind => {
        if let (Some(key), Some(result)) = (&record.key, value.get("result")) {
          nested_results.insert(key, decode(result));
        }
      }
      CommitChange::Entry(_)
      | CommitChange::Task(_)
      | CommitChange::Submission(_)
      | CommitChange::Conversation(_)
      | CommitChange::Document(_) => {}
    }
  }
  if view_ops.is_empty() && entries.is_empty() && tasks.is_empty() && submissions.is_empty() {
    return Vec::new();
  }
  submissions.sort_by_key(|record| record.id);
  let was = Parts::of(before);
  let now = Parts::of(after);
  let mut events: Vec<AgentEvent> = Vec::new();

  let slots_before: IndexMap<_, _> = was
    .slots()
    .iter()
    .map(|slot| (call_id(slot), slot))
    .collect();
  let nested_before = nested_by_task(was.nested());
  let slots = now.slots();
  let nested = now.nested();
  let previous_slot = |slot: &JsonValue| slots_before.get(call_id(slot)).copied();
  let previous_nested = |slot: &JsonValue| nested_before.get(&nested_task(slot)).copied();
  for slot in slots.iter().chain(nested) {
    let nested_call = slot.get("parentCallId").is_some();
    let previous = if nested_call {
      previous_nested(slot)
    } else {
      previous_slot(slot)
    };
    if !is_status(Some(slot), "running") || is_status(previous, "running") {
      continue;
    }
    let args = if nested_call {
      slot["arguments"].clone()
    } else {
      slot
        .get("taskId")
        .map(decode::<TaskId>)
        .and_then(|id| tasks.get(&id))
        .and_then(|record| record.state.checkpoint())
        .and_then(|checkpoint| checkpoint.get("arguments"))
        .cloned()
        .unwrap_or_else(JsonValue::object)
    };
    events.push(AgentEvent::ToolExecutionStart {
      call: call_of(slot),
      args,
    });
  }
  let generation_before = was.live("generation");
  let generation = now.live("generation");
  let partial_before = get(generation_before, "message");
  let partial = get(generation, "message");
  if let Some(partial) = partial {
    if partial_before.is_none() {
      events.push(AgentEvent::MessageStart {
        message: decode(partial),
      });
    } else if !same(Some(partial), partial_before) {
      let message: AssistantMessage = decode(partial);
      events.push(AgentEvent::MessageUpdate {
        usage: message.usage,
        changes: message_changes(view_ops, &message),
      });
    }
  }
  let model_updates = slots
    .iter()
    .enumerate()
    .map(|(index, slot)| (("tools", index), slot, previous_slot(slot)));
  let nested_updates = nested
    .iter()
    .enumerate()
    .map(|(index, slot)| (("nestedTools", index), slot, previous_nested(slot)));
  for (at, slot, previous) in model_updates.chain(nested_updates) {
    if let Some(previous) = previous
      .filter(|previous| is_status(Some(previous), "running") && is_status(Some(slot), "running"))
    {
      let change = tool_update(view_ops, at, slot, previous);
      if change.changed() {
        events.push(change.event(slot));
      }
    }
  }
  let retry = get(generation, "retry");
  let retry_before = get(generation_before, "retry");
  if let (Some(generation), Some(retry), None) = (generation, retry, retry_before) {
    events.push(AgentEvent::AutoRetryStart {
      attempt: decode(&generation["attempt"]),
      at: decode(&retry["at"]),
      error_message: str_at(retry, "error").to_owned(),
    });
  }
  if let (Some(generation_before), Some(_), None) = (generation_before, retry_before, retry) {
    events.push(AgentEvent::AutoRetryEnd {
      attempt: decode(&generation_before["attempt"]),
    });
  }
  if let Some(deferred) = get(generation, "deferred") {
    let poll_at = &deferred["pollAt"];
    let previous = get(get(generation_before, "deferred"), "pollAt");
    if !same(Some(poll_at), previous) {
      events.push(AgentEvent::DeferredPoll {
        poll_at: decode(poll_at),
      });
    }
  }

  let existing = slots_before.iter().map(|(id, &previous)| {
    (
      previous,
      slots.iter().find(|candidate| call_id(candidate) == *id),
    )
  });
  let added = slots.iter().filter(|slot| previous_slot(slot).is_none());
  let tool_ends: Vec<_> = ending_slots(existing, added)
    .map(|slot| {
      let entry = if is_status(Some(slot), "done") {
        let id = slot.get("entry").and_then(decode::<Option<EntryId>>);
        entries.iter().copied().find(|entry| Some(entry.id) == id)
      } else {
        result_of(&entries, call_id(slot))
      };
      ToolEnd { slot, entry }
    })
    .collect();
  let nested_now = nested_by_task(nested);
  let existing = nested_before
    .iter()
    .rev()
    .map(|(id, &previous)| (previous, nested_now.get(id).copied()));
  let added = nested
    .iter()
    .rev()
    .filter(|slot| previous_nested(slot).is_none());
  for slot in ending_slots(existing, added) {
    let task_id = nested_task(slot);
    events.push(AgentEvent::ToolExecutionEnd {
      call: call_of(slot),
      entry: None,
      result: nested_results.get(task_id.to_string().as_str()).cloned(),
    });
  }

  let mut started_partial = partial_before;
  for entry in &entries {
    events.extend(
      tool_ends
        .iter()
        .filter(|end| end.entry.is_some_and(|ended| std::ptr::eq(ended, *entry)))
        .map(ToolEnd::event),
    );
    let Some(message) = entry.model.as_ref().and_then(|model| model.first()) else {
      events.push(AgentEvent::EntryAppended {
        entry: Arc::clone(entry),
      });
      continue;
    };
    let streamed = matches!(message, Message::Assistant(_)) && started_partial.take().is_some();
    if !streamed {
      events.push(AgentEvent::MessageStart {
        message: message.clone(),
      });
    }
    events.push(AgentEvent::MessageEnd {
      entry: Arc::clone(entry),
    });
  }
  events.extend(
    tool_ends
      .iter()
      .filter(|end| end.entry.is_none())
      .map(ToolEnd::event),
  );

  let compactions_before = was.compactions();
  let compactions = now.compactions();
  let has_compaction = |list: &[JsonValue], task_id: &JsonValue| {
    list.iter().any(|status| status["taskId"] == *task_id)
  };
  for status in compactions_before {
    if !has_compaction(compactions, &status["taskId"]) {
      events.push(AgentEvent::CompactionEnd {
        task_id: decode(&status["taskId"]),
        reason: decode(&status["reason"]),
      });
    }
  }
  let mut turn_ended = false;
  for task in tasks.values() {
    let status = task.state.status();
    let generation_task = task.kind == GENERATION_KIND;
    if generation_task && status == TaskStatus::Completing && held.insert(task.id) {
      turn_ended = true;
    }
    if status != TaskStatus::Terminal {
      continue;
    }
    if generation_task && !held.remove(&task.id) {
      turn_ended = true;
    }
    let message = match task.state.outcome() {
      Some(TaskOutcome::Faulted { error }) => Some(error.message.clone()),
      Some(TaskOutcome::Orphaned { reason }) => Some(reason.clone()),
      Some(
        TaskOutcome::Completed { .. } | TaskOutcome::Failed { .. } | TaskOutcome::Aborted { .. },
      )
      | None => None,
    };
    if let Some(message) = message {
      events.push(AgentEvent::TaskFailed {
        task_id: task.id,
        kind: task.kind.clone(),
        message,
      });
    }
  }
  if turn_ended {
    events.push(AgentEvent::TurnEnd);
  }
  let run = now.live("run");
  let run_before = was.live("run");
  let run_changed = first_input(run) != first_input(run_before);
  if let Some(run_before) = run_before {
    if run_changed {
      events.push(AgentEvent::RunEnd {
        inputs: decode(&run_before["inputs"]),
      });
    }
  }

  events.extend(submissions.iter().map(|record| AgentEvent::Submission {
    record: (*record).clone(),
  }));
  if !same(now.inbox, was.inbox) {
    events.push(AgentEvent::InboxUpdate {
      items: queued(now.inbox),
    });
  }
  if !same(now.agent, was.agent) {
    events.push(AgentEvent::AgentChanged {
      agent: now.agent.map_or_default(decode),
    });
  }
  if !same(now.usage, was.usage) {
    events.push(AgentEvent::UsageChanged {
      usage: now.usage.map_or_default(decode),
    });
  }
  for status in compactions {
    if !has_compaction(compactions_before, &status["taskId"]) {
      events.push(AgentEvent::CompactionStart {
        task_id: decode(&status["taskId"]),
        reason: decode(&status["reason"]),
        blocking: status["blocking"].as_bool().unwrap_or_default(),
      });
    }
  }
  if let Some(run) = run {
    if run_changed {
      events.push(AgentEvent::RunStart {
        inputs: decode(&run["inputs"]),
      });
    }
    let task_id = &run["taskId"];
    if !same(Some(task_id), get(run_before, "taskId"))
      && tasks
        .get(&decode::<TaskId>(task_id))
        .is_some_and(|record| record.kind == GENERATION_KIND)
    {
      events.push(AgentEvent::TurnStart);
    }
  }
  events
}

fn partial_path() -> [Seg; 4] {
  [
    Seg::from("docs"),
    Seg::from("pi.live"),
    Seg::from("generation"),
    Seg::from("message"),
  ]
}

fn is_key(segment: Option<&Seg>, key: &str) -> bool {
  matches!(segment, Some(Seg::Key(other)) if &**other == key)
}

fn message_changes(view_ops: &[Op], message: &AssistantMessage) -> Vec<MessageChange> {
  let whole_message = || {
    vec![MessageChange::Message {
      message: message.clone(),
    }]
  };
  let partial_path = partial_path();
  let mut changes = Vec::new();
  let mut whole: HashSet<usize> = HashSet::new();
  for op in view_ops {
    let path = op.path();
    if !path.starts_with(&partial_path) {
      if partial_path.starts_with(path) {
        return whole_message();
      }
      continue;
    }
    let rest = &path[partial_path.len()..];
    if is_key(rest.first(), "usage") {
      continue;
    }
    if !is_key(rest.first(), "content") {
      return whole_message();
    }
    if rest.len() == 1 {
      let Op::Splice(_, start, 0, items) = op else {
        return whole_message();
      };
      for (offset, item) in items.iter().enumerate() {
        let content_index = start + offset;
        let block: AssistantContentBlock = decode(item);
        changes.push(match item["type"].as_str() {
          Some("text") => MessageChange::TextStart {
            content_index,
            block,
          },
          Some("thinking") => MessageChange::ThinkingStart {
            content_index,
            block,
          },
          _ => MessageChange::ToolcallStart {
            content_index,
            block,
          },
        });
      }
      continue;
    }
    let Some(Seg::Index(content_index)) = rest.get(1) else {
      return whole_message();
    };
    let content_index = *content_index;
    let field = rest.get(2);
    if whole.contains(&content_index) {
      continue;
    }
    match op {
      Op::Append(_, delta) if rest.len() == 3 && is_key(field, "text") => {
        changes.push(MessageChange::TextDelta {
          content_index,
          delta: delta.clone(),
        });
      }
      Op::Append(_, delta) if rest.len() == 3 && is_key(field, "thinking") => {
        changes.push(MessageChange::ThinkingDelta {
          content_index,
          delta: delta.clone(),
        });
      }
      Op::Append(_, delta) if is_key(field, "arguments") => {
        changes.push(MessageChange::ToolcallDelta {
          content_index,
          path: rest[3..].iter().map(PathSegment::from).collect(),
          delta: delta.clone(),
        });
      }
      Op::Replace(_)
      | Op::Set(..)
      | Op::Delete(_)
      | Op::Append(..)
      | Op::Truncate(..)
      | Op::Splice(..)
      | Op::Move(..) => {
        whole.insert(content_index);
        let Some(block) = message.content.get(content_index) else {
          return whole_message();
        };
        changes.push(MessageChange::Block {
          content_index,
          block: block.clone(),
        });
      }
    }
  }
  changes
}

fn nested_by_task(list: &[JsonValue]) -> IndexMap<TaskId, &JsonValue> {
  list.iter().map(|slot| (nested_task(slot), slot)).collect()
}

fn tool_update(
  view_ops: &[Op],
  (list, index): (&'static str, usize),
  slot: &JsonValue,
  previous: &JsonValue,
) -> ProgressChange {
  let output_path = [
    Seg::from("docs"),
    Seg::from("pi.live"),
    Seg::from(list),
    Seg::from(index),
    Seg::from("output"),
  ];
  let mut trim_start = 0;
  let mut append = String::new();
  let mut set = false;
  for op in view_ops {
    if !op.path().starts_with(&output_path) {
      continue;
    }
    match op {
      Op::Truncate(_, count) => trim_start += count,
      Op::Append(_, text) => append.push_str(text),
      Op::Replace(_) | Op::Set(..) | Op::Delete(_) | Op::Splice(..) | Op::Move(..) => {
        set = true;
      }
    }
  }
  let output_now = slot.get("output");
  let output = if !set && (trim_start > 0 || !append.is_empty()) {
    Some(ToolOutputUpdate::Window {
      trim_start: (trim_start > 0).then_some(trim_start),
      append: (!append.is_empty()).then_some(append),
    })
  } else if set || !same(output_now, previous.get("output")) {
    Some(ToolOutputUpdate::Set {
      set: output_now
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_owned(),
    })
  } else {
    None
  };
  let details = (!same(slot.get("details"), previous.get("details")))
    .then(|| slot.get("details").cloned().unwrap_or(JsonValue::Null));
  let diagnostics = (!same(slot.get("diagnostics"), previous.get("diagnostics")))
    .then(|| slot.get("diagnostics").map_or_default(decode));
  ProgressChange {
    output,
    details,
    diagnostics,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_removed_round_ends_only_its_unfinished_calls_in_order() {
    let slots = JsonValue::parse(
      r#"[
                {"callId":"first","status":"running"},
                {"callId":"second","status":"done"},
                {"callId":"third","status":"pending"}
            ]"#,
    )
    .unwrap();
    let removed = slots.as_array().unwrap().iter().map(|slot| (slot, None));
    let ended: Vec<_> = ending_slots(removed, std::iter::empty())
      .map(call_id)
      .collect();
    assert_eq!(ended, ["first", "third"]);
  }
}

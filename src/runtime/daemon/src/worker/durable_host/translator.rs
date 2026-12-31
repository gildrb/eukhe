use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eukhe_chord::json::JsonValue;
use eukhe_core::session::context::messages::{
  COMPACTION_OUTCOME_CUSTOM_TYPE, REFINEMENT_AUDIT_CUSTOM_TYPE,
};
use eukhe_core::{
  session::ProviderWireEvent,
  storage::{
    CustomEntryData, CustomStateData, BASH_ENTRY, BRANCH_SUMMARY_ENTRY, CUSTOM_ENTRY,
    CUSTOM_STATE_ENTRY,
  },
};
use eukhe_durable::entries::{UserData, ASSISTANT_ENTRY, COMPACTION_ENTRY, USER_ENTRY};
use eukhe_durable::harness::types::{AgentState, CompactionReason, ConversationRetryPolicy};
use eukhe_durable::harness::usage::UsageState;
use eukhe_durable::harness::{
  summary_task_id, AgentEvent, MessageChange, PathSegment, QueuedItem, SnapshotEvent,
  ToolEventCall, ToolOutputUpdate, ToolSlotStatus, COMPACTION_TASK, GENERATION_TASK, TOOL_TASK,
};
use eukhe_durable::types::{
  EntryData as _, EntryId, EntryRecord, SubmissionId, SubmissionRecord, SubmissionState, TaskId,
  WriteSubmission,
};
use eukhe_tokens::{ModelRef, Part, Tokenizer};
use eukhe_types::ai::{TextContent, UserContentBlock};
use eukhe_types::daemon::{
  CompactionResult, ErrorSeverity, Failover, FailoverReason, SessionEvent, StreamUpdate,
  ToolOutput, TurnAnswer,
};
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::pi_ai::{AssistantContentBlock, AssistantMessage, Message, StopReason, Usage};
use eukhe_types::session::{AgentMessage, CustomMessage};
use serde::Deserialize as _;
use serde_json::{Map, Value};

use super::wire_messages::{
  assistant_context_tokens, assistant_wire_message, entry_data, entry_wire_message,
  partial_wire_message, to_wire,
};

const NO_RESULT_TEXT: &str = "Tool execution ended without a result";

const OUTPUT_COUNT_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoalesceMode {
  Coalesced,
  Immediate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunningTool {
  pub call_id: String,
  pub name: String,
  pub args: Value,
  pub output: String,
  pub details: Option<Value>,
  pub started_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirrorRetry {
  pub attempt: u64,
  pub max_attempts: Option<u64>,
  pub retry_at_ms: u64,
  pub error: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConversationMirror {
  pub entries: Vec<Arc<EntryRecord>>,
  pub run: Option<Vec<SubmissionId>>,
  pub partial: Option<AssistantMessage>,
  pub tools: Vec<RunningTool>,
  pub compactions: Vec<(TaskId, CompactionReason)>,
  pub inbox: Vec<QueuedItem>,
  pub agent: AgentState,
  pub usage: UsageState,
  pub retry: Option<MirrorRetry>,
}

impl ConversationMirror {
  #[must_use]
  pub fn from_snapshot(snapshot: &SnapshotEvent) -> Self {
    let generation = snapshot.generation.as_ref();
    let partial = generation.and_then(|generation| generation.message.clone());
    let tools = snapshot
      .tools
      .iter()
      .filter(|slot| slot.status == ToolSlotStatus::Running)
      .map(|slot| RunningTool {
        call_id: slot.call_id.clone(),
        name: slot.name.clone(),
        args: tool_call_arguments(&snapshot.entries, partial.as_ref(), &slot.call_id),
        output: slot.output.clone().unwrap_or_default(),
        details: slot.details.as_ref().map(Value::from),
        started_at_ms: None,
      })
      .collect();
    Self {
      entries: snapshot.entries.clone(),
      run: snapshot.run.as_ref().map(|run| run.inputs.clone()),
      partial,
      tools,
      compactions: snapshot
        .compactions
        .iter()
        .map(|status| (status.task_id, status.reason))
        .collect(),
      inbox: snapshot.inbox.clone(),
      agent: snapshot.agent.clone(),
      usage: snapshot.usage.clone(),
      retry: generation.and_then(|generation| {
        generation.retry.as_ref().map(|retry| MirrorRetry {
          attempt: generation.attempt,
          max_attempts: None,
          retry_at_ms: unix_ms(retry.at),
          error: retry.error.clone(),
        })
      }),
    }
  }

  #[must_use]
  pub fn is_streaming(&self) -> bool {
    self.run.is_some()
  }

  #[must_use]
  pub fn is_compacting(&self) -> bool {
    !self.compactions.is_empty()
  }

  #[must_use]
  pub fn tool(&self, call_id: &str) -> Option<&RunningTool> {
    self.tools.iter().find(|tool| tool.call_id == call_id)
  }
}

#[derive(Debug)]
struct PlacedSummary {
  task_id: Option<TaskId>,
  entry_id: EntryId,
  summary: String,
  tokens_before: u64,
}

#[derive(Debug, Default)]
struct Failures {
  generation: Option<String>,
  tools: Vec<(TaskId, String)>,
  compactions: Vec<(TaskId, String)>,
}

impl Failures {
  fn record(
    &mut self,
    task_id: TaskId,
    kind: &str,
    message: &str,
    live: Option<&ConversationMirror>,
  ) {
    if kind == GENERATION_TASK.definition().name() {
      self.generation = Some(message.to_owned());
    } else if kind == TOOL_TASK.definition().name()
      && live.is_none_or(|mirror| !mirror.tools.is_empty())
    {
      self.tools.push((task_id, message.to_owned()));
    } else if kind == COMPACTION_TASK.definition().name()
      && live.is_none_or(|mirror| mirror.compactions.iter().any(|(id, _)| *id == task_id))
    {
      self.compactions.push((task_id, message.to_owned()));
    }
  }

  fn take(pending: &mut Vec<(TaskId, String)>, task: Option<TaskId>) -> Option<String> {
    let index = pending
      .iter()
      .position(|(id, _)| task.is_none_or(|task| task == *id))?;
    Some(pending.remove(index).1)
  }

  fn clear_tasks(&mut self) {
    self.tools.clear();
    self.compactions.clear();
  }
}

#[derive(Debug, Default)]
struct ManualClaim {
  instructions: Option<String>,
  task_id: Option<TaskId>,
  settle: ClaimSettle,
}

#[derive(Debug, Default)]
enum ClaimSettle {
  #[default]
  Open,
  Command(Box<SessionEvent>),
  TaskEnded,
}

#[derive(Debug, PartialEq)]
pub enum ManualSettle {
  Emit(Box<SessionEvent>),
  Deferred,
  NoTask,
}

#[derive(Debug)]
struct PlacingEnd {
  task_id: TaskId,
  reason: CompactionReason,
  write: SubmissionId,
}

#[derive(Debug)]
pub struct EventTranslator {
  mirror: ConversationMirror,
  pub(in crate::worker) answered: Option<(SubmissionId, EntryId)>,
  summary_history: std::sync::OnceLock<Arc<super::super::summary::SummaryHistory>>,
  mode: CoalesceMode,
  parked: Option<StreamUpdate>,
  ended_blocks: Vec<usize>,
  counted: Option<(Instant, u64)>,
  count_interval: Duration,
  turn_from: usize,
  summaries: Vec<PlacedSummary>,
  placed_entries: Vec<EntryId>,
  failures: Failures,
  run_messages: Vec<AgentMessage>,
  manual_claim: Option<ManualClaim>,
  held_ends: Vec<(TaskId, CompactionReason)>,
  placing: Vec<PlacingEnd>,
  retry_episode: Option<RetryEpisode>,
  retry_policy: Option<RetryPolicySource>,
}

#[derive(Debug, Default)]
struct RetryEpisode {
  retries: u64,
  final_error: String,
}

#[derive(Clone)]
pub struct RetryPolicySource(Arc<dyn Fn() -> ConversationRetryPolicy + Send + Sync>);

impl RetryPolicySource {
  #[must_use]
  pub fn new(read: impl Fn() -> ConversationRetryPolicy + Send + Sync + 'static) -> Self {
    Self(Arc::new(read))
  }
}

impl std::fmt::Debug for RetryPolicySource {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.write_str("RetryPolicySource")
  }
}

fn run_start_first(events: &[AgentEvent]) -> Vec<&AgentEvent> {
  let Some(start) = events
    .iter()
    .position(|event| matches!(event, AgentEvent::RunStart { .. }))
  else {
    return events.iter().collect();
  };
  let mut to = start;
  while to > 0
    && matches!(
      events[to - 1],
      AgentEvent::MessageStart { .. }
        | AgentEvent::MessageEnd { .. }
        | AgentEvent::EntryAppended { .. }
        | AgentEvent::Submission { .. }
        | AgentEvent::InboxUpdate { .. }
    )
  {
    to -= 1;
  }
  let end = if matches!(events.get(start + 1), Some(AgentEvent::TurnStart)) {
    start + 2
  } else {
    start + 1
  };
  let placed: Vec<EntryId> = events
    .iter()
    .filter_map(|event| {
      if let AgentEvent::Submission { record } = event {
        record.state.entry()
      } else {
        None
      }
    })
    .collect();
  let placed_entry = |event: Option<&AgentEvent>| match event {
    Some(AgentEvent::MessageEnd { entry } | AgentEvent::EntryAppended { entry }) => {
      placed.contains(&entry.id)
    }
    _ => false,
  };
  let moves = |index: usize| {
    index >= to
      || placed_entry(events.get(index))
      || (matches!(events[index], AgentEvent::MessageStart { .. })
        && placed_entry(events.get(index + 1)))
  };
  let mut ordered = Vec::with_capacity(events.len());
  ordered.extend(
    (0..start)
      .filter(|&index| !moves(index))
      .map(|index| &events[index]),
  );
  ordered.extend(&events[start..end]);
  ordered.extend(
    (0..start)
      .filter(|&index| moves(index))
      .map(|index| &events[index]),
  );
  ordered.extend(&events[end..]);
  ordered
}

impl EventTranslator {
  #[must_use]
  pub fn new(snapshot: &SnapshotEvent, mode: CoalesceMode) -> Self {
    Self {
      mirror: ConversationMirror::from_snapshot(snapshot),
      answered: None,
      summary_history: std::sync::OnceLock::new(),
      mode,
      parked: None,
      ended_blocks: Vec::new(),
      counted: None,
      count_interval: OUTPUT_COUNT_INTERVAL,
      turn_from: 0,
      summaries: Vec::new(),
      failures: Failures::default(),
      placed_entries: Vec::new(),
      run_messages: Vec::new(),
      manual_claim: None,
      held_ends: Vec::new(),
      placing: Vec::new(),
      retry_episode: None,
      retry_policy: None,
    }
  }

  #[must_use]
  pub fn with_retry_policy(mut self, policy: RetryPolicySource) -> Self {
    self.retry_policy = Some(policy);
    self
  }

  fn max_attempts(&self) -> Option<u64> {
    self
      .retry_policy
      .as_ref()
      .map(|source| u64::from((source.0)().max_retries))
  }

  #[must_use]
  pub fn mirror(&self) -> &ConversationMirror {
    &self.mirror
  }

  pub(crate) fn summary_history(&self) -> Arc<super::super::summary::SummaryHistory> {
    Arc::clone(self.summary_history.get_or_init(|| {
      Arc::new(super::super::summary::SummaryHistory::new(
        self.mirror.entries.clone(),
      ))
    }))
  }

  pub fn claim_manual_compaction(&mut self, instructions: Option<String>) {
    self.manual_claim = Some(ManualClaim {
      instructions,
      ..ManualClaim::default()
    });
  }

  pub fn settle_manual_compaction(
    &mut self,
    end_frame: SessionEvent,
    task_started: bool,
  ) -> ManualSettle {
    let Some(claim) = self.manual_claim.as_mut() else {
      return ManualSettle::NoTask;
    };
    if let ClaimSettle::TaskEnded = &claim.settle {
      self.manual_claim = None;
      return ManualSettle::Emit(Box::new(end_frame));
    }
    if claim.task_id.is_some() || task_started {
      claim.settle = ClaimSettle::Command(Box::new(end_frame));
      return ManualSettle::Deferred;
    }
    self.manual_claim = None;
    ManualSettle::NoTask
  }

  pub fn translate_batch(&mut self, events: &[AgentEvent]) -> Vec<SessionEvent> {
    for event in events {
      if let AgentEvent::TaskFailed {
        task_id,
        kind,
        message,
      } = event
      {
        self.failures.record(*task_id, kind, message, /*live*/ None);
      }
    }
    let mut frames = Vec::new();
    let mut ordered = run_start_first(events);
    if let Some(retry) = ordered
      .iter()
      .position(|event| matches!(event, AgentEvent::AutoRetryStart { .. }))
    {
      let tail = &mut ordered[retry..];
      if let Some(end) = tail.iter().position(|event| {
        matches!(event, AgentEvent::MessageEnd { entry }
                    if entry.kind.as_str() == ASSISTANT_ENTRY.kind())
      }) {
        tail[..=end].rotate_left(1);
      }
    }
    for event in ordered {
      let first = frames.len();
      self.translate_into(event, &mut frames);
      // The submission and its input entry are committed in the same batch,
      // but the entry event comes first. Correlate only the live user event;
      // don't change the transcript, provider messages or run history.
      let AgentEvent::MessageEnd { entry } = event else {
        continue;
      };
      let Some(SessionEvent::MessageEnd {
        message: AgentMessage::User(user),
      }) = frames[first..].last_mut()
      else {
        continue;
      };
      if UserData::decode(entry.data.as_ref()).is_ok_and(|data| {
        matches!(
          data.origin,
          InputOrigin::Report {
            report: Report::ChildExited { .. }
              | Report::ChildStopped { .. }
              | Report::ChildFailed { .. }
          }
        )
      }) {
        user
          .rest
          .insert("childReport".to_owned(), Value::Bool(true));
        continue;
      }
      if let Some(public) = events.iter().find_map(|event| match event {
        AgentEvent::Submission { record } if record.state.entry() == Some(entry.id) => record
          .request_id
          .as_deref()
          .and_then(crate::prompt_admission::acp_admission),
        _ => None,
      }) {
        user
          .rest
          .insert("admissionId".to_owned(), Value::from(public));
      }
    }
    self.failures.clear_tasks();
    frames
  }

  pub fn translate(&mut self, event: &AgentEvent) -> Vec<SessionEvent> {
    let mut out = Vec::new();
    if let AgentEvent::TaskFailed {
      task_id,
      kind,
      message,
    } = event
    {
      self
        .failures
        .record(*task_id, kind, message, Some(&self.mirror));
      return out;
    }
    if matches!(event, AgentEvent::Snapshot(_)) {
      self.failures.clear_tasks();
    }
    self.translate_into(event, &mut out);
    out
  }

  fn translate_into(&mut self, event: &AgentEvent, out: &mut Vec<SessionEvent>) {
    match event {
      AgentEvent::Snapshot(snapshot) => self.reset(snapshot, out),
      AgentEvent::RunStart { inputs } => {
        self.flush_into(out);
        self.mirror.run = Some(inputs.clone());
        self.answered = None;
        self.placed_entries.clear();
        self.turn_from = 0;
        out.push(SessionEvent::AgentStart);
      }
      AgentEvent::RunEnd { .. } => {
        self.flush_into(out);
        self.end_failed_episode(out);
        self.turn_from = 0;
        out.push(SessionEvent::AgentEnd {
          messages: std::mem::take(&mut self.run_messages),
        });
        self.mirror.run = None;
        self.mirror.partial = None;
        self.mirror.tools.clear();
        self.mirror.retry = None;
      }
      AgentEvent::TurnStart => {
        self.flush_into(out);
        self.failures.generation = None;
        self.turn_from = self.run_messages.len();
        out.push(SessionEvent::TurnStart);
      }
      AgentEvent::TurnEnd => {
        self.flush_into(out);
        self.end_failed_episode(out);
        out.push(self.turn_end());
      }
      AgentEvent::MessageStart { message } => self.message_start(message, out),
      AgentEvent::MessageUpdate { usage, changes } => {
        self.message_update(*usage, changes, out);
      }
      AgentEvent::MessageEnd { entry } => self.message_end(entry, out),
      AgentEvent::EntryAppended { entry } => {
        if entry.kind == CUSTOM_ENTRY.kind() {
          self.shown_message(entry, out);
        } else if let Some(frame) = refine_complete_frame(entry) {
          self.flush_into(out);
          out.push(frame);
        }
        self.placed_entries.retain(|id| *id != entry.id);
        self.mirror.entries.push(Arc::clone(entry));
        let _ = self.summary_history.take();
      }
      AgentEvent::ToolExecutionStart { call, .. }
      | AgentEvent::ToolExecutionUpdate { call, .. }
      | AgentEvent::ToolExecutionEnd { call, .. }
        if call.parent_tool_call_id.is_some() => {}
      AgentEvent::ToolExecutionStart { call, args } => {
        self.tool_start(&call.tool_call_id, &call.tool_name, args, out);
      }
      AgentEvent::ToolExecutionUpdate {
        call,
        output,
        details,
        ..
      } => self.tool_update(
        &call.tool_call_id,
        &call.tool_name,
        output.as_ref(),
        details.as_ref(),
        out,
      ),
      AgentEvent::ToolExecutionEnd { call, entry, .. } => {
        self.tool_end(call, entry.as_deref(), out);
      }
      AgentEvent::InboxUpdate { items } => {
        self.mirror.inbox.clone_from(items);
        self.end_lost_placements(out);
      }
      AgentEvent::AutoRetryStart {
        attempt,
        at,
        error_message,
      } => self.retry_start(*attempt, *at, error_message, out),
      AgentEvent::AutoRetryEnd { .. } => {
        self.flush_into(out);
        self.mirror.retry = None;
      }
      AgentEvent::AgentChanged { agent } => self.mirror.agent = agent.clone(),
      AgentEvent::UsageChanged { usage } => self.mirror.usage = usage.clone(),
      AgentEvent::TaskFailed { kind, message, .. } => {
        if kind == GENERATION_TASK.definition().name() {
          self.failures.generation = Some(message.clone());
        }
      }
      AgentEvent::CompactionStart {
        task_id, reason, ..
      } => {
        self.flush_into(out);
        if !self.mirror.compactions.iter().any(|(id, _)| id == task_id) {
          self.mirror.compactions.push((*task_id, *reason));
        }
        let mut custom_instructions = None;
        if let Some(claim) = self.manual_claim.as_mut() {
          if claim.task_id.is_none() && *reason == CompactionReason::Manual {
            claim.task_id = Some(*task_id);
          }
          if claim.task_id == Some(*task_id) {
            custom_instructions.clone_from(&claim.instructions);
          }
        }
        out.push(SessionEvent::CompactionStart {
          reason: *reason,
          custom_instructions,
        });
      }
      AgentEvent::CompactionEnd { task_id, reason } => {
        self.compaction_end(*task_id, *reason, out);
      }
      AgentEvent::Submission { record } => {
        if matches!(record.state, SubmissionState::Input(_)) {
          self.answered = record.state.answer().map(|answer| (record.id, answer));
        }
        self.summary_write(record, out);
        if let Some(entry) = record.state.entry() {
          self.placed_entries.push(entry);
        }
      }
      AgentEvent::DeferredPoll { .. } => {}
    }
  }

  fn turn_end(&mut self) -> SessionEvent {
    let mut error = self.failures.generation.take();
    let turn = &self.run_messages[self.turn_from..];
    let answer = turn_answer(turn).inspect(|answer| {
      let settled = matches!(
          &answer.message,
          AgentMessage::Assistant(message)
              if !matches!(message.stop_reason, eukhe_types::ai::StopReason::ToolUse)
      );
      if settled {
        error = None;
      }
    });
    SessionEvent::TurnEnd { answer, error }
  }

  fn tool_start(
    &mut self,
    call_id: &str,
    name: &str,
    args: &JsonValue,
    out: &mut Vec<SessionEvent>,
  ) {
    self.flush_into(out);
    let args = Value::from(args);
    out.push(SessionEvent::ToolExecutionStart {
      tool_call_id: call_id.to_owned(),
      tool_name: name.to_owned(),
      args: args.clone(),
    });
    let tool = RunningTool {
      call_id: call_id.to_owned(),
      name: name.to_owned(),
      args,
      output: String::new(),
      details: None,
      started_at_ms: Some(unix_ms(now_ms())),
    };
    if let Some(running) = self.tool_mut(call_id) {
      *running = tool;
    } else {
      self.mirror.tools.push(tool);
    }
  }

  fn retry_start(
    &mut self,
    attempt: u64,
    at: f64,
    error_message: &str,
    out: &mut Vec<SessionEvent>,
  ) {
    self.flush_into(out);
    self.mirror.partial = None;
    let max_attempts = self.max_attempts();
    self.mirror.retry = Some(MirrorRetry {
      attempt,
      max_attempts,
      retry_at_ms: unix_ms(at),
      error: error_message.to_owned(),
    });
    self.record_retry(error_message);
    out.push(SessionEvent::AutoRetryStart {
      attempt,
      max_attempts,
      delay_ms: retry_delay_ms(at, now_ms()),
      error_message: error_message.to_owned(),
      failover: None,
    });
  }

  fn record_retry(&mut self, error_message: &str) {
    let episode = self.retry_episode.get_or_insert_with(RetryEpisode::default);
    episode.retries += 1;
    error_message.clone_into(&mut episode.final_error);
  }

  fn end_failed_episode(&mut self, out: &mut Vec<SessionEvent>) {
    let Some(episode) = self.retry_episode.take() else {
      return;
    };
    out.push(Self::auto_retry_end(
      false,
      episode.retries,
      Some(episode.final_error),
      None,
    ));
  }

  pub fn provider_event(&mut self, event: &ProviderWireEvent, out: &mut Vec<SessionEvent>) {
    self.flush_into(out);
    let frame = match event {
      ProviderWireEvent::AutoRetryStart {
        attempt,
        max_attempts,
        delay_ms,
        error_message,
        backup_model,
      } => {
        self.record_retry(error_message);
        SessionEvent::AutoRetryStart {
          attempt: u64::from(*attempt),
          max_attempts: Some(u64::from(*max_attempts)),
          delay_ms: *delay_ms,
          error_message: error_message.clone(),
          failover: Some(Failover {
            reason: FailoverReason::Backup,
            backup_model: backup_model.clone(),
          }),
        }
      }
      ProviderWireEvent::AutoRetryEnd {
        success,
        attempt,
        final_error,
        restored_model,
      } => {
        self.retry_episode = None;
        Self::auto_retry_end(
          *success,
          u64::from(*attempt),
          final_error.clone(),
          restored_model.clone(),
        )
      }
      ProviderWireEvent::PromptProgress(progress) => SessionEvent::PromptProgress {
        progress: *progress,
      },
    };
    out.push(frame);
  }

  fn auto_retry_end(
    success: bool,
    attempt: u64,
    final_error: Option<String>,
    restored_model: Option<String>,
  ) -> SessionEvent {
    SessionEvent::AutoRetryEnd {
      success,
      attempt,
      final_error,
      restored_model,
    }
  }

  fn settle_retry_episode(&mut self, message: &AssistantMessage, out: &mut Vec<SessionEvent>) {
    let Some(episode) = self.retry_episode.as_mut() else {
      return;
    };
    match message.stop_reason {
      StopReason::Error => {
        message
          .error_message
          .as_deref()
          .filter(|error| !error.is_empty())
          .unwrap_or("Unknown error")
          .clone_into(&mut episode.final_error);
      }
      StopReason::Aborted => {}
      StopReason::Stop
      | StopReason::Length
      | StopReason::ToolUse
      | StopReason::Pending
      | StopReason::Deferred => {
        out.push(Self::auto_retry_end(true, episode.retries, None, None));
        self.retry_episode = None;
      }
    }
  }

  pub fn flush(&mut self) -> Option<SessionEvent> {
    let parked = self.parked.take()?;
    self.update_frame(parked)
  }

  fn update_frame(&mut self, update: StreamUpdate) -> Option<SessionEvent> {
    let partial = self.mirror.partial.as_mut()?;
    let due = self
      .counted
      .is_none_or(|(at, tokens)| tokens == 0 || at.elapsed() >= self.count_interval);
    let output_tokens = due.then(|| {
      let tokens = partial_output_tokens(partial);
      self.counted = Some((Instant::now(), tokens));
      tokens
    });
    Some(SessionEvent::MessageUpdate {
      message: partial_wire_message(partial)?,
      assistant_message_event: update,
      output_tokens,
    })
  }

  #[must_use]
  pub fn has_parked(&self) -> bool {
    self.parked.is_some()
  }

  fn flush_into(&mut self, out: &mut Vec<SessionEvent>) {
    if let Some(frame) = self.flush() {
      out.push(frame);
    }
  }

  fn reset(&mut self, snapshot: &SnapshotEvent, out: &mut Vec<SessionEvent>) {
    self.mirror = ConversationMirror::from_snapshot(snapshot);
    self.answered = None;
    let _ = self.summary_history.take();
    self.parked = None;
    self.ended_blocks.clear();
    self.counted = None;
    self.failures.generation = None;
    self.summaries.clear();
    self.placed_entries.clear();
    self.retry_episode = None;
    for (_, reason) in std::mem::take(&mut self.held_ends) {
      out.push(unsuccessful_end(reason));
    }
    self.end_lost_placements(out);
  }

  fn end_lost_placements(&mut self, out: &mut Vec<SessionEvent>) {
    let inbox = &self.mirror.inbox;
    let (kept, lost): (Vec<PlacingEnd>, Vec<PlacingEnd>) = std::mem::take(&mut self.placing)
      .into_iter()
      .partition(|placing| inbox.iter().any(|item| item.id == placing.write));
    self.placing = kept;
    if !lost.is_empty() {
      self.flush_into(out);
    }
    for placing in lost {
      out.push(unsuccessful_end(placing.reason));
    }
  }

  fn tool_mut(&mut self, call_id: &str) -> Option<&mut RunningTool> {
    self
      .mirror
      .tools
      .iter_mut()
      .find(|tool| tool.call_id == call_id)
  }

  fn emit_message_end(&mut self, message: AgentMessage, out: &mut Vec<SessionEvent>) {
    self.run_messages.push(message.clone());
    out.push(SessionEvent::MessageEnd { message });
  }

  fn message_start(&mut self, message: &Message, out: &mut Vec<SessionEvent>) {
    let Message::Assistant(message) = message else {
      return;
    };
    self.flush_into(out);
    out.extend(start_frame(message));
    self.mirror.partial = Some(message.clone());
    self.ended_blocks.clear();
    self.counted = None;
  }

  fn message_update(
    &mut self,
    usage: Usage,
    changes: &[MessageChange],
    out: &mut Vec<SessionEvent>,
  ) {
    if let Some(partial) = &mut self.mirror.partial {
      partial.usage = usage;
    }
    for change in changes {
      let whole = matches!(change, MessageChange::Message { .. });
      let boundary = matches!(change, MessageChange::Block { .. }) || whole;
      if boundary && (whole || self.mirror.partial.is_some()) {
        self.flush_into(out);
        self.counted = None;
      }
      let Some(update) = self.apply_change(change, usage) else {
        continue;
      };
      if !boundary && self.mode == CoalesceMode::Coalesced {
        self.park(update);
      } else {
        out.extend(self.update_frame(update));
      }
    }
  }

  fn apply_change(&mut self, change: &MessageChange, usage: Usage) -> Option<StreamUpdate> {
    let mut start = |index: usize, block: &AssistantContentBlock, update| {
      let content = &mut self.mirror.partial.as_mut()?.content;
      content.insert(index.min(content.len()), block.clone());
      Some(update)
    };
    match change {
      MessageChange::TextStart {
        content_index,
        block,
      } => start(*content_index, block, StreamUpdate::TextStart),
      MessageChange::ThinkingStart {
        content_index,
        block,
      } => start(*content_index, block, StreamUpdate::ThinkingStart),
      MessageChange::ToolcallStart {
        content_index,
        block,
      } => start(*content_index, block, StreamUpdate::ToolcallStart),
      MessageChange::TextDelta {
        content_index,
        delta,
      } => {
        let content = &mut self.mirror.partial.as_mut()?.content;
        if let Some(AssistantContentBlock::Text(text)) = content.get_mut(*content_index) {
          text.text = format!("{}{delta}", text.text).into();
        }
        Some(StreamUpdate::TextDelta {
          delta: delta.clone(),
        })
      }
      MessageChange::ThinkingDelta {
        content_index,
        delta,
      } => {
        let content = &mut self.mirror.partial.as_mut()?.content;
        if let Some(AssistantContentBlock::Thinking(thinking)) = content.get_mut(*content_index) {
          thinking.thinking = format!("{}{delta}", thinking.thinking).into();
        }
        Some(StreamUpdate::ThinkingDelta {
          delta: delta.clone(),
        })
      }
      MessageChange::ToolcallDelta {
        content_index,
        path,
        delta,
      } => {
        let content = &mut self.mirror.partial.as_mut()?.content;
        if let Some(AssistantContentBlock::ToolCall(call)) = content.get_mut(*content_index) {
          append_at(&mut call.arguments, path, delta);
        }
        Some(StreamUpdate::ToolcallDelta {
          delta: delta.clone(),
        })
      }
      MessageChange::Block {
        content_index,
        block,
      } => {
        let content = &mut self.mirror.partial.as_mut()?.content;
        if let Some(slot) = content.get_mut(*content_index) {
          *slot = block.clone();
        } else {
          content.push(block.clone());
        }
        self.ended_blocks.push(*content_index);
        Some(match block {
          AssistantContentBlock::Text(_) => StreamUpdate::TextEnd,
          AssistantContentBlock::Thinking(_) => StreamUpdate::ThinkingEnd,
          AssistantContentBlock::ToolCall(_) => StreamUpdate::ToolcallEnd,
        })
      }
      MessageChange::Message { message } => {
        self.mirror.partial = Some(AssistantMessage {
          usage,
          ..message.clone()
        });
        self.ended_blocks.clear();
        Some(StreamUpdate::Message)
      }
    }
  }

  fn park(&mut self, update: StreamUpdate) {
    match (&mut self.parked, update) {
      (Some(StreamUpdate::TextDelta { delta: parked }), StreamUpdate::TextDelta { delta })
      | (
        Some(StreamUpdate::ThinkingDelta { delta: parked }),
        StreamUpdate::ThinkingDelta { delta },
      )
      | (
        Some(StreamUpdate::ToolcallDelta { delta: parked }),
        StreamUpdate::ToolcallDelta { delta },
      ) => parked.push_str(&delta),
      (parked, update) => *parked = Some(update),
    }
  }

  fn complete_stream(&mut self, message: &AssistantMessage, out: &mut Vec<SessionEvent>) {
    let partial = if let Some(partial) = self.mirror.partial.take() {
      partial
    } else {
      let mut start = message.clone();
      start.content.clear();
      out.extend(start_frame(&start));
      self.ended_blocks.clear();
      start
    };
    let changes = completion_changes(&partial, message, &self.ended_blocks);
    self.mirror.partial = Some(partial);
    self.message_update(message.usage, &changes, out);
  }

  fn message_end(&mut self, entry: &Arc<EntryRecord>, out: &mut Vec<SessionEvent>) {
    let kind = entry.kind.as_str();
    if self.placed_entries.contains(&entry.id) {
      self.shown_message(entry, out);
    } else if kind == ASSISTANT_ENTRY.kind() {
      let message = entry_message(entry).and_then(Message::as_assistant);
      if let Some(message) = message {
        self.counted = None;
        self.flush_into(out);
        if self.mode == CoalesceMode::Immediate {
          self.complete_stream(message, out);
        } else if self.mirror.partial.is_none() {
          out.extend(start_frame(message));
        }
        if let Some(message) = assistant_wire_message(message) {
          self.emit_message_end(message, out);
        }
        self.settle_retry_episode(message, out);
      }
      self.mirror.partial = None;
      self.ended_blocks.clear();
    } else if kind == COMPACTION_ENTRY.kind() {
      // Reported by its `compaction_end`.
      (eukhe_core::session::context::compaction::compaction_summary_text(entry)).map_or_else(
        |error| {
          eprintln!(
            "eukhe-daemon worker: compaction entry {} has malformed data: {error}",
            entry.id
          );
        },
        |summary| {
          self.summaries.push(PlacedSummary {
            task_id: entry.by_task_id,
            entry_id: entry.id,
            summary,
            tokens_before: self
              .mirror
              .entries
              .iter()
              .rev()
              .map(Arc::as_ref)
              .find_map(assistant_context_tokens)
              .unwrap_or(0),
          });
        },
      );
    } else if kind == USER_ENTRY.kind() && self.suppressed_input_row() {
    } else if kind != BASH_ENTRY.kind() && kind != BRANCH_SUMMARY_ENTRY.kind() {
      self.shown_message(entry, out);
    }
    self.mirror.entries.push(Arc::clone(entry));
    let _ = self.summary_history.take();
  }

  fn suppressed_input_row(&self) -> bool {
    self.mirror.entries.last().is_some_and(|row| {
      row.kind.as_str() == CUSTOM_ENTRY.kind()
        && row.model.is_none()
        && entry_data::<CustomEntryData>(row).is_some_and(|data| data.input)
    })
  }

  fn tool_update(
    &mut self,
    call_id: &str,
    name: &str,
    output: Option<&ToolOutputUpdate>,
    details: Option<&JsonValue>,
    out: &mut Vec<SessionEvent>,
  ) {
    self.flush_into(out);
    let index = if let Some(index) = self
      .mirror
      .tools
      .iter()
      .position(|tool| tool.call_id == call_id)
    {
      index
    } else {
      self.mirror.tools.push(RunningTool {
        call_id: call_id.to_owned(),
        name: name.to_owned(),
        args: Value::Object(Map::new()),
        output: String::new(),
        details: None,
        started_at_ms: None,
      });
      self.mirror.tools.len() - 1
    };
    let tool = &mut self.mirror.tools[index];
    if let Some(output) = output {
      apply_output(&mut tool.output, output);
    }
    if let Some(details) = details {
      let details = Value::from(details);
      tool.details = (!details.is_null()).then_some(details);
    }
    let text = starting_note(tool.details.as_ref()).unwrap_or(&tool.output);
    out.push(SessionEvent::ToolExecutionUpdate {
      tool_call_id: tool.call_id.clone(),
      tool_name: tool.name.clone(),
      args: tool.args.clone(),
      partial_result: ToolOutput {
        content: vec![text_block(text)],
        details: tool.details.clone(),
      },
    });
  }

  fn tool_end(
    &mut self,
    call: &ToolEventCall,
    entry: Option<&EntryRecord>,
    out: &mut Vec<SessionEvent>,
  ) {
    self.flush_into(out);
    let call_id = call.tool_call_id.as_str();
    self.mirror.tools.retain(|tool| tool.call_id != call_id);
    let result_entry = entry
      .and_then(entry_message)
      .and_then(|message| match message {
        Message::ToolResult(result) => Some(result),
        Message::System(_) | Message::User(_) | Message::Assistant(_) => None,
      });
    let (result, is_error) = if let Some(result) = result_entry {
      (
        ToolOutput {
          content: to_wire(&result.content).unwrap_or_default(),
          details: result.details.clone().filter(|details| !details.is_null()),
        },
        result.is_error,
      )
    } else {
      let message = Failures::take(&mut self.failures.tools, call.task_id);
      (
        ToolOutput {
          content: vec![text_block(message.as_deref().unwrap_or(NO_RESULT_TEXT))],
          details: None,
        },
        true,
      )
    };
    out.push(SessionEvent::ToolExecutionEnd {
      tool_call_id: call_id.to_owned(),
      tool_name: call.tool_name.clone(),
      result,
      is_error,
    });
  }

  fn shown_message(&mut self, entry: &EntryRecord, out: &mut Vec<SessionEvent>) {
    let Some(message): Option<AgentMessage> = entry_wire_message(entry).as_ref().and_then(to_wire)
    else {
      return;
    };
    self.flush_into(out);
    out.push(SessionEvent::MessageStart {
      message: message.clone(),
      assistant_message_event: None,
    });
    let end = if let AgentMessage::Custom(row) = &message {
      self.outcome_end(row)
    } else {
      None
    };
    self.emit_message_end(message, out);
    out.extend(end);
  }

  fn outcome_end(&mut self, row: &CustomMessage) -> Option<SessionEvent> {
    let details = outcome_details(row)?;
    let reason = details.reason?;
    let outcome = details.outcome?;
    let (aborted, error_severity) = match outcome {
      OutcomeKind::Skipped => (false, Some(ErrorSeverity::Warning)),
      OutcomeKind::Failed => (false, None),
      OutcomeKind::Cancelled => (true, None),
      OutcomeKind::Other => return None,
    };
    if details.reported == Value::Bool(true) {
      if reason != CompactionReason::Overflow || outcome != OutcomeKind::Failed {
        return None;
      }
    } else {
      let index = self
        .held_ends
        .iter()
        .position(|(_, held)| *held == reason)?;
      self.held_ends.remove(index);
    }
    let error_message = (!aborted).then(|| row.content.loose_text());
    Some(crate::compaction::compaction_end_unsuccessful(
      reason,
      aborted,
      error_message,
      error_severity,
      None,
    ))
  }

  fn compaction_end(
    &mut self,
    task_id: TaskId,
    reason: CompactionReason,
    out: &mut Vec<SessionEvent>,
  ) {
    self.flush_into(out);
    self.mirror.compactions.retain(|(id, _)| *id != task_id);
    let summary = self
      .summaries
      .iter()
      .position(|summary| summary.task_id == Some(task_id))
      .or_else(|| self.summaries.len().checked_sub(1))
      .map(|index| self.summaries.remove(index));
    let failure = Failures::take(&mut self.failures.compactions, Some(task_id));
    if let Some(claim) = self
      .manual_claim
      .as_mut()
      .filter(|claim| claim.task_id == Some(task_id))
    {
      if let ClaimSettle::Command(frame) =
        std::mem::replace(&mut claim.settle, ClaimSettle::TaskEnded)
      {
        out.push(*frame);
        self.manual_claim = None;
      }
      return;
    }
    if summary.is_none() && reason != CompactionReason::Manual {
      self.held_ends.push((task_id, reason));
      return;
    }
    out.push(summary_end(reason, summary, failure));
  }

  fn summary_write(&mut self, record: &SubmissionRecord, out: &mut Vec<SessionEvent>) {
    let (SubmissionState::Write(write), Some(task_id)) = (
      &record.state,
      record.request_id.as_deref().and_then(summary_task_id),
    ) else {
      return;
    };
    let names = |(id, _): &(TaskId, CompactionReason)| *id == task_id;
    match write {
      WriteSubmission::Queued => {
        if let Some(index) = self.held_ends.iter().position(names) {
          let (task_id, reason) = self.held_ends.remove(index);
          self.placing.push(PlacingEnd {
            task_id,
            reason,
            write: record.id,
          });
        }
      }
      WriteSubmission::Done { entry } => {
        let summary = self
          .summaries
          .iter()
          .position(|summary| summary.entry_id == *entry)
          .map(|index| self.summaries.remove(index));
        self.finish_placing(task_id, out, |reason| summary_end(reason, summary, None));
      }
      WriteSubmission::Unanswered { .. } => {
        self.finish_placing(task_id, out, |reason| {
          crate::compaction::compaction_end_unsuccessful(
            reason,
            false,
            Some(crate::compaction::durable::ALREADY_COMPACTED.to_owned()),
            Some(ErrorSeverity::Warning),
            None,
          )
        });
      }
    }
  }

  fn finish_placing(
    &mut self,
    task_id: TaskId,
    out: &mut Vec<SessionEvent>,
    event: impl FnOnce(CompactionReason) -> SessionEvent,
  ) {
    if let Some(index) = self
      .placing
      .iter()
      .position(|placing| placing.task_id == task_id)
    {
      let PlacingEnd { reason, .. } = self.placing.remove(index);
      self.flush_into(out);
      out.push(event(reason));
    }
  }
}

fn summary_end(
  reason: CompactionReason,
  summary: Option<PlacedSummary>,
  error_message: Option<String>,
) -> SessionEvent {
  let has_summary = summary.is_some();
  let will_retry = reason == CompactionReason::Overflow && has_summary;
  let error_message = error_message.filter(|_| !has_summary);
  SessionEvent::CompactionEnd {
    reason,
    result: summary.map(|summary| CompactionResult {
      summary: summary.summary,
      first_kept_entry_id: None,
      tokens_before: summary.tokens_before,
    }),
    aborted: false,
    will_retry,
    error_message,
    error_severity: None,
    custom_instructions: None,
  }
}

fn unsuccessful_end(reason: CompactionReason) -> SessionEvent {
  crate::compaction::compaction_end_unsuccessful(reason, false, None, None, None)
}

#[derive(serde::Deserialize)]
struct OutcomeDetails {
  #[serde(default)]
  reported: Value,
  #[serde(default)]
  outcome: Option<OutcomeKind>,
  #[serde(default)]
  reason: Option<CompactionReason>,
}

#[derive(serde::Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum OutcomeKind {
  Skipped,
  Failed,
  Cancelled,
  #[serde(other)]
  Other,
}

fn outcome_details(row: &CustomMessage) -> Option<OutcomeDetails> {
  if row.custom_type != COMPACTION_OUTCOME_CUSTOM_TYPE {
    return None;
  }
  OutcomeDetails::deserialize(row.details.as_ref()?).ok()
}

fn refine_complete_frame(entry: &EntryRecord) -> Option<SessionEvent> {
  if entry.kind != CUSTOM_STATE_ENTRY.kind() {
    return None;
  }
  let data = entry_data::<CustomStateData>(entry)?;
  if data.custom_type != REFINEMENT_AUDIT_CUSTOM_TYPE {
    return None;
  }
  Some(SessionEvent::RefineComplete {
    result: data.data.unwrap_or(Value::Null),
  })
}

fn start_frame(message: &AssistantMessage) -> Option<SessionEvent> {
  Some(SessionEvent::MessageStart {
    message: assistant_wire_message(message)?,
    assistant_message_event: Some(StreamUpdate::Start),
  })
}

fn partial_output_tokens(partial: &AssistantMessage) -> u64 {
  let tokenizer = Tokenizer::for_model(ModelRef {
    id: &partial.model,
    provider: partial.provider.as_str(),
    api: partial.api.as_str(),
  });
  let parts: Vec<Part<'_>> = partial
    .content
    .iter()
    .filter_map(|block| match block {
      AssistantContentBlock::Text(text) => Some(Part::Text(&text.text)),
      AssistantContentBlock::Thinking(thinking) => {
        (thinking.redacted != Some(true)).then_some(Part::Text(&thinking.thinking))
      }
      AssistantContentBlock::ToolCall(call) => Some(Part::ToolCall {
        name: &call.name,
        arguments: serde_json::to_string(&call.arguments)
          .unwrap_or_default()
          .into(),
      }),
    })
    .collect();
  tokenizer.count_parts(&parts)
}

fn text_block(text: &str) -> UserContentBlock {
  UserContentBlock::Text(TextContent {
    text: text.into(),
    text_signature: None,
    cache_breakpoint: None,
    rest: Map::new(),
  })
}

fn completion_changes(
  partial: &AssistantMessage,
  message: &AssistantMessage,
  ended: &[usize],
) -> Vec<MessageChange> {
  let whole = || {
    vec![MessageChange::Message {
      message: message.clone(),
    }]
  };
  if partial.content.len() > message.content.len() {
    return whole();
  }
  let mut changes = Vec::new();
  for (content_index, block) in message.content.iter().enumerate() {
    let streamed = match partial.content.get(content_index) {
      Some(streamed) if streamed == block => {
        if !ended.contains(&content_index) {
          changes.push(MessageChange::Block {
            content_index,
            block: block.clone(),
          });
        }
        continue;
      }
      Some(streamed) => streamed.clone(),
      None => {
        let (started, change) = match block {
          AssistantContentBlock::Text(settled) => {
            let mut started = settled.clone();
            started.text = "".into();
            let started = AssistantContentBlock::Text(started);
            let change = MessageChange::TextStart {
              content_index,
              block: started.clone(),
            };
            (started, change)
          }
          AssistantContentBlock::Thinking(settled) => {
            let mut started = settled.clone();
            started.thinking = "".into();
            let started = AssistantContentBlock::Thinking(started);
            let change = MessageChange::ThinkingStart {
              content_index,
              block: started.clone(),
            };
            (started, change)
          }
          AssistantContentBlock::ToolCall(settled) => {
            let mut started = settled.clone();
            started.arguments.clear();
            let started = AssistantContentBlock::ToolCall(started);
            let change = MessageChange::ToolcallStart {
              content_index,
              block: started.clone(),
            };
            (started, change)
          }
        };
        changes.push(change);
        started
      }
    };
    let (rest, thinking) = match (&streamed, block) {
      (AssistantContentBlock::Text(streamed), AssistantContentBlock::Text(settled)) => {
        (settled.text.strip_prefix(streamed.text.as_ref()), false)
      }
      (AssistantContentBlock::Thinking(streamed), AssistantContentBlock::Thinking(settled)) => (
        settled.thinking.strip_prefix(streamed.thinking.as_ref()),
        true,
      ),
      (AssistantContentBlock::ToolCall(_), AssistantContentBlock::ToolCall(_)) => (Some(""), false),
      _ => (None, false),
    };
    let Some(rest) = rest else {
      return whole();
    };
    if !rest.is_empty() {
      let delta = rest.to_owned();
      changes.push(if thinking {
        MessageChange::ThinkingDelta {
          content_index,
          delta,
        }
      } else {
        MessageChange::TextDelta {
          content_index,
          delta,
        }
      });
    }
    changes.push(MessageChange::Block {
      content_index,
      block: block.clone(),
    });
  }
  changes
}

fn append_at(arguments: &mut Map<String, Value>, path: &[PathSegment], delta: &str) {
  let Some((PathSegment::Key(first), rest)) = path.split_first() else {
    return;
  };
  let Some(mut value) = arguments.get_mut(first) else {
    return;
  };
  for segment in rest {
    let next = match (segment, value) {
      (PathSegment::Key(key), Value::Object(object)) => object.get_mut(key),
      (PathSegment::Index(index), Value::Array(items)) => items.get_mut(*index),
      _ => None,
    };
    let Some(next) = next else {
      return;
    };
    value = next;
  }
  if let Value::String(text) = value {
    text.push_str(delta);
  }
}

fn apply_output(output: &mut String, update: &ToolOutputUpdate) {
  match update {
    ToolOutputUpdate::Set { set } => set.clone_into(output),
    ToolOutputUpdate::Window { trim_start, append } => {
      if let Some(units) = trim_start {
        trim_utf16_front(output, *units);
      }
      if let Some(append) = append {
        output.push_str(append);
      }
    }
  }
}

fn trim_utf16_front(text: &mut String, units: usize) {
  let mut dropped = 0;
  let mut cut = text.len();
  for (index, ch) in text.char_indices() {
    if dropped >= units {
      cut = index;
      break;
    }
    dropped += ch.len_utf16();
  }
  text.drain(..cut);
}

fn starting_note(details: Option<&Value>) -> Option<&str> {
  let details = details?;
  if details.get("status").and_then(Value::as_str) != Some("starting") {
    return None;
  }
  details.get("message").and_then(Value::as_str)
}

fn turn_answer(turn: &[AgentMessage]) -> Option<TurnAnswer> {
  let at = turn
    .iter()
    .rposition(|message| matches!(message, AgentMessage::Assistant(_)))?;
  Some(TurnAnswer {
    message: turn[at].clone(),
    tool_results: turn[at + 1..]
      .iter()
      .filter(|message| matches!(message, AgentMessage::ToolResult(_)))
      .cloned()
      .collect(),
  })
}

fn entry_message(entry: &EntryRecord) -> Option<&Message> {
  entry.model.as_deref().and_then(<[Message]>::first)
}

fn tool_call_arguments(
  entries: &[Arc<EntryRecord>],
  partial: Option<&AssistantMessage>,
  call_id: &str,
) -> Value {
  let find = |message: &AssistantMessage| {
    message.content.iter().find_map(|block| match block {
      AssistantContentBlock::ToolCall(call) if call.id == call_id => {
        Some(Value::Object(call.arguments.clone()))
      }
      AssistantContentBlock::ToolCall(_)
      | AssistantContentBlock::Text(_)
      | AssistantContentBlock::Thinking(_) => None,
    })
  };
  partial
    .and_then(find)
    .or_else(|| {
      entries.iter().rev().find_map(|entry| {
        entry_message(entry)
          .and_then(Message::as_assistant)
          .and_then(find)
      })
    })
    .unwrap_or_else(|| Value::Object(Map::new()))
}

fn retry_delay_ms(at: f64, from: f64) -> u64 {
  unix_ms(at - from)
}

fn now_ms() -> f64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0)
}

fn unix_ms(at: f64) -> u64 {
  Duration::try_from_secs_f64(at.max(0.0) / 1000.0)
    .map_or(0, |at| u64::try_from(at.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
#[path = "translator/tests.rs"]
mod tests;

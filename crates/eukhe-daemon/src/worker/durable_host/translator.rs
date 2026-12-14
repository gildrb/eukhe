//! Durable agent events -> the typed [`SessionEvent`]s every view folds.
//!
//! The Harness publishes one batch of [`AgentEvent`]s per commit for the
//! shown conversation. [`EventTranslator`] keeps a [`ConversationMirror`] of
//! that conversation (seeded by the stream's snapshot) and turns each event
//! into session events: `agent_start`, `message_*`, `tool_execution_*`,
//! `auto_retry_*`, `compaction_*`, and so on. Envelope and sequence stamping
//! stay with the caller.
//!
//! In [`CoalesceMode::Coalesced`] the streamed `message_update` frames park in
//! one slot instead of going out per change: same-kind updates merge their
//! delta text, a kind switch replaces the parked update, and block ends
//! (`text_end`, ...) and every other frame flush it first, so wire order
//! matches uncoalesced streaming. The parked frame is built from the current
//! partial when it flushes ([`EventTranslator::flush`], the worker's 50 ms
//! timer).
//!
//! A `message_update` carries the partial's output tokens counted with its
//! model's tokenizer (`outputTokens`) when the worker recounted: at a block
//! end, a whole-message change, a message's last update and its first
//! update with output, and otherwise at most every
//! [`OUTPUT_COUNT_INTERVAL`]. The tokenizer caches its fragment counts, so
//! a recount pays only for the block still growing.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eukhe_chord::json::JsonValue;
use eukhe_core::durable::messages::{COMPACTION_OUTCOME_CUSTOM_TYPE, REFINEMENT_AUDIT_CUSTOM_TYPE};
use eukhe_core::durable::{
    CustomEntryData, CustomStateData, ProviderWireEvent, BASH_ENTRY, BRANCH_SUMMARY_ENTRY,
    CUSTOM_ENTRY, CUSTOM_STATE_ENTRY,
};
use eukhe_durable::entries::{ASSISTANT_ENTRY, COMPACTION_ENTRY, USER_ENTRY};
use eukhe_durable::harness::types::{AgentState, CompactionReason, ConversationRetryPolicy};
use eukhe_durable::harness::usage::UsageState;
use eukhe_durable::harness::{
    summary_task_id, AgentEvent, MessageChange, PathSegment, QueuedItem, SnapshotEvent,
    ToolEventCall, ToolOutputUpdate, ToolSlotStatus, COMPACTION_TASK, GENERATION_TASK, TOOL_TASK,
};
use eukhe_durable::types::{
    EntryId, EntryRecord, SubmissionId, SubmissionRecord, SubmissionState, TaskId, WriteSubmission,
};
use eukhe_tokens::{ModelRef, Part, Tokenizer};
use eukhe_types::ai::{TextContent, UserContent, UserContentBlock};
use eukhe_types::daemon::{
    CompactionReason as WireCompactionReason, CompactionResult, ErrorSeverity, Failover,
    FailoverReason, SessionEvent, StreamUpdate, ToolOutput, TurnAnswer,
};
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, Message, StopReason, ThinkingContent, ToolCall, Usage,
};
use eukhe_types::session::{AgentMessage, CustomMessage};
use serde::Deserialize as _;
use serde_json::{Map, Value};

use super::wire_messages::{
    assistant_context_tokens, assistant_wire_message, entry_data, entry_wire_message, to_wire,
};

/// Result text of a tool that ended without a result entry or a known failure.
const NO_RESULT_TEXT: &str = "Tool execution ended without a result";

/// The least time between two output counts of a streaming message.
const OUTPUT_COUNT_INTERVAL: Duration = Duration::from_millis(250);

/// How streamed `message_update` frames go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoalesceMode {
    /// Park updates in one slot; the caller flushes them on a timer.
    Coalesced,
    /// One frame per message change; an assistant message's `message_end`
    /// first streams the changes its committed partials missed (the
    /// json/rpc event streams: every answer streams start to end).
    Immediate,
}

/// One running tool as the events describe it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunningTool {
    pub call_id: String,
    pub name: String,
    pub args: Value,
    pub output: String,
    pub details: Option<Value>,
    /// When its start event arrived (Unix ms); `None` for a call a
    /// snapshot found running (the stored round has no start time).
    pub started_at_ms: Option<u64>,
}

/// A failed request waiting out its retry, as the events describe it.
#[derive(Debug, Clone, PartialEq)]
pub struct MirrorRetry {
    /// The generation attempt the wait leads to.
    pub attempt: u64,
    /// The retries the session's policy allows, when known.
    pub max_attempts: Option<u64>,
    /// When the next attempt goes out (Unix ms).
    pub retry_at_ms: u64,
    /// The failure being retried.
    pub error: String,
}

/// The shown conversation's state as its events describe it (initialized
/// from the stream's `SnapshotEvent`, replaced by any later `Snapshot` event).
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationMirror {
    /// Every entry, append order; the snapshot's records are shared with
    /// the stream that delivered them.
    pub entries: Vec<Arc<EntryRecord>>,
    /// Live run inputs (busy iff Some).
    pub run: Option<Vec<SubmissionId>>,
    /// In-flight assistant message (message changes applied).
    pub partial: Option<AssistantMessage>,
    pub tools: Vec<RunningTool>,
    pub compactions: Vec<(TaskId, CompactionReason)>,
    pub inbox: Vec<QueuedItem>,
    pub agent: AgentState,
    pub usage: UsageState,
    pub retry: Option<MirrorRetry>,
}

impl ConversationMirror {
    /// The mirror a snapshot describes. Running tool slots carry no
    /// arguments; they come from the tool call in the partial or the latest
    /// assistant entry that made it (`{}` when neither has it).
    #[must_use]
    pub fn from_snapshot(snapshot: &SnapshotEvent) -> Self {
        let partial = snapshot
            .generation
            .as_ref()
            .and_then(|generation| generation.message.clone());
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
            retry: snapshot.generation.as_ref().and_then(|generation| {
                generation.retry.as_ref().map(|retry| MirrorRetry {
                    attempt: generation.attempt,
                    max_attempts: None,
                    retry_at_ms: unix_ms(retry.at),
                    error: retry.error.clone(),
                })
            }),
        }
    }

    /// Whether a run is live.
    #[must_use]
    pub fn is_streaming(&self) -> bool {
        self.run.is_some()
    }

    /// Whether a compaction is live.
    #[must_use]
    pub fn is_compacting(&self) -> bool {
        !self.compactions.is_empty()
    }

    /// The running tool of `call_id`.
    #[must_use]
    pub fn tool(&self, call_id: &str) -> Option<&RunningTool> {
        self.tools.iter().find(|tool| tool.call_id == call_id)
    }
}

/// A placed compaction summary waiting for its `compaction_end`.
#[derive(Debug)]
struct PlacedSummary {
    task_id: Option<TaskId>,
    /// The summary entry.
    entry_id: EntryId,
    summary: String,
    /// Context size the last answer before the summary measured.
    tokens_before: u64,
}

/// A task failure a later frame reports (`tool_execution_end` of a faulted
/// tool, `compaction_end` of a faulted compaction).
#[derive(Debug)]
struct Failure {
    task_id: TaskId,
    kind: String,
    message: String,
}

/// The `compact` command's claim on its manual compaction: the run's
/// `compaction_start` carries the command's instructions, and its
/// `compaction_end` is the command's frame (the `CompactionResult` its
/// response carries, or the abort), emitted by whichever side settles last.
#[derive(Debug, Default)]
struct ManualClaim {
    instructions: Option<String>,
    /// The claimed task, bound at the first manual `compaction_start`.
    task_id: Option<TaskId>,
    /// The claimed task's `compaction_end` arrived before the command's frame.
    ended: bool,
    /// The command's end frame, waiting for the task's `compaction_end`.
    end_frame: Option<SessionEvent>,
}

/// Where [`EventTranslator::settle_manual_compaction`] placed the `compact`
/// command's `compaction_end` frame.
#[derive(Debug, PartialEq)]
pub enum ManualSettle {
    /// The claimed task already ended: the caller emits the frame now.
    Emit(Box<SessionEvent>),
    /// The claimed task's `compaction_end` emits the frame.
    Deferred,
    /// No compaction task started: nothing of the run reached the wire.
    NoTask,
}

/// A background compaction whose `compaction_end` waits for the write
/// that places its summary.
#[derive(Debug)]
struct PlacingEnd {
    task_id: TaskId,
    reason: CompactionReason,
    /// The summary's write submission, queued in the inbox.
    write: SubmissionId,
}

/// Translates one conversation's agent events into wire session events.
#[derive(Debug)]
pub struct EventTranslator {
    mirror: ConversationMirror,
    mode: CoalesceMode,
    /// The parked `message_update` change, its deltas merged.
    parked: Option<StreamUpdate>,
    /// The content indices of the streaming message whose block end
    /// (`text_end`, ...) went out.
    ended_blocks: Vec<usize>,
    /// When the streaming message's output tokens were last counted (the
    /// count's end), and the count; `None` makes the next update count.
    counted: Option<(Instant, u64)>,
    /// The least time between two output counts of a streaming message:
    /// [`OUTPUT_COUNT_INTERVAL`].
    count_interval: Duration,
    /// A generation failure since the last turn boundary.
    turn_error: Option<String>,
    /// Where the current turn's messages start in `run_messages`.
    turn_from: usize,
    summaries: Vec<PlacedSummary>,
    /// Entries the batch's submissions place (the wire frames they open
    /// with): every `AgentEvent::Submission`'s entry since the last run
    /// start, so a `MessageEnd` streaming one goes out ahead of the run
    /// start ([`Self::run_start_first`], [`Self::translate_into`]).
    placed_entries: Vec<EntryId>,
    /// Tool and compaction failures not reported yet.
    failures: Vec<Failure>,
    /// A batch's failures were collected ahead ([`Self::translate_batch`]).
    failures_prescanned: bool,
    /// The running run's messages, carried by its `agent_end`.
    run_messages: Vec<AgentMessage>,
    /// The `compact` command's manual run ([`Self::claim_manual_compaction`]).
    manual_claim: Option<ManualClaim>,
    /// Threshold/overflow compactions that ended without a summary, oldest
    /// first: their `compaction_end` waits for the `compaction_outcome`
    /// row the eukhe compaction observer appends once the task settled (TS
    /// `_endCompactionUnsuccessfully` broadcasts the disclosure row first,
    /// then the end event shaped by its outcome), unless the summary's
    /// write submission queued in the same commit (then it moves to
    /// `placing`). A snapshot ends them all: the outcome row may have gone
    /// by in the events the snapshot replaces.
    held_ends: Vec<(TaskId, CompactionReason)>,
    /// Background compactions that ended while a run was live: their
    /// summary waits in the inbox for the run's next boundary, and their
    /// `compaction_end` for that write's settlement. Writes outlive runs
    /// (an aborted run leaves them queued), so a run end keeps them; a
    /// write that leaves the inbox with no settlement ends its compaction
    /// as unsuccessful.
    placing: Vec<PlacingEnd>,
    /// The open retry episode (TS `auto_retry_start` ... `auto_retry_end`).
    retry_episode: Option<RetryEpisode>,
    /// The session's retry policy: the wire's `maxAttempts`.
    retry_policy: Option<RetryPolicySource>,
}

/// One retry episode: pi-durable pairs every retry wait with its own
/// `AutoRetryEnd` when the next attempt starts, while the wire (TS) closes
/// the whole episode once — recovered on the next settled answer, failed at
/// the turn's end.
#[derive(Debug, Default)]
struct RetryEpisode {
    /// Retry starts so far (the durable retries plus provider switches).
    retries: u64,
    /// The newest failed attempt's error.
    final_error: String,
}

/// The session's resolved retry policy (settings `retry`), read when a
/// retry starts.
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

/// A batch's events in emit order: a run start (with its own `TurnStart`)
/// moves ahead of the inputs placed in the same commit, so `agent_start` /
/// `turn_start` precede the user message frames (TS order). The placed
/// inputs are the block right before the run start (a start on an idle
/// conversation) and every entry a submission of the batch points at: a
/// run's end places the next run's inputs in its own commit, where the
/// durable events list them ahead of the ending run's `TurnEnd` /
/// `RunEnd` — on the wire they open the next run.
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
        .filter_map(|event| match event {
            AgentEvent::Submission { record } => record.state.entry(),
            _ => None,
        })
        .collect();
    let placed_entry = |event: Option<&AgentEvent>| match event {
        Some(AgentEvent::MessageEnd { entry } | AgentEvent::EntryAppended { entry }) => {
            placed.contains(&entry.id)
        }
        _ => false,
    };
    // A message's start goes with its end.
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
            mode,
            parked: None,
            ended_blocks: Vec::new(),
            counted: None,
            count_interval: OUTPUT_COUNT_INTERVAL,
            turn_error: None,
            turn_from: 0,
            summaries: Vec::new(),
            failures: Vec::new(),
            placed_entries: Vec::new(),
            failures_prescanned: false,
            run_messages: Vec::new(),
            manual_claim: None,
            held_ends: Vec::new(),
            placing: Vec::new(),
            retry_episode: None,
            retry_policy: None,
        }
    }

    /// Report every retry start's `maxAttempts` from `policy`.
    #[must_use]
    pub fn with_retry_policy(mut self, policy: RetryPolicySource) -> Self {
        self.retry_policy = Some(policy);
        self
    }

    /// The retries the session's policy allows, when the translator has
    /// the policy.
    fn max_attempts(&self) -> Option<u64> {
        self.retry_policy
            .as_ref()
            .map(|source| u64::from((source.0)().max_retries))
    }

    #[must_use]
    pub fn mirror(&self) -> &ConversationMirror {
        &self.mirror
    }

    /// Claim the next manual compaction for the `compact` command: its
    /// `compaction_start` carries `instructions`, and its `compaction_end`
    /// is the frame [`Self::settle_manual_compaction`] provides.
    pub fn claim_manual_compaction(&mut self, instructions: Option<String>) {
        self.manual_claim = Some(ManualClaim {
            instructions,
            ..ManualClaim::default()
        });
    }

    /// Settle the claim with the command's `compaction_end` frame.
    /// `task_started` says the run certainly started a task (it completed
    /// or was aborted); otherwise only a bound claim proves one.
    pub fn settle_manual_compaction(
        &mut self,
        end_frame: SessionEvent,
        task_started: bool,
    ) -> ManualSettle {
        let Some(claim) = self.manual_claim.as_mut() else {
            return ManualSettle::NoTask;
        };
        if claim.ended {
            self.manual_claim = None;
            return ManualSettle::Emit(Box::new(end_frame));
        }
        if claim.task_id.is_some() || task_started {
            claim.end_frame = Some(end_frame);
            return ManualSettle::Deferred;
        }
        self.manual_claim = None;
        ManualSettle::NoTask
    }

    /// Apply one commit's batch in order. Unlike event-by-event
    /// [`Self::translate`], the batch's task failures are known up front, so a
    /// faulted tool's `tool_execution_end` and a faulted compaction's
    /// `compaction_end` carry their failure message although the durable
    /// events list failures after those ends. A retried attempt's
    /// `message_end` goes out before its `auto_retry_start` although the
    /// durable events list the retry wait first: the attempt ends the
    /// message it streamed, never a second one.
    pub fn translate_batch(&mut self, events: &[AgentEvent]) -> Vec<SessionEvent> {
        for event in events {
            if let AgentEvent::TaskFailed {
                task_id,
                kind,
                message,
            } = event
            {
                self.report_failed(*task_id, kind, message);
            }
        }
        self.failures_prescanned = true;
        let mut frames = Vec::new();
        let mut ordered = run_start_first(events);
        // The durable runtime commits a retried attempt's entry with its
        // retry wait and lists the wait (live progress) ahead of the entry.
        let retry = ordered
            .iter()
            .position(|event| matches!(event, AgentEvent::AutoRetryStart { .. }));
        let attempt_end = retry.and_then(|retry| {
            ordered[retry..]
                .iter()
                .position(|event| {
                    matches!(event, AgentEvent::MessageEnd { entry }
                        if entry.kind.as_str() == ASSISTANT_ENTRY.kind())
                })
                .map(|offset| retry + offset)
        });
        if let (Some(retry), Some(attempt_end)) = (retry, attempt_end) {
            ordered[retry..=attempt_end].rotate_left(1);
        }
        for event in ordered {
            self.translate_into(event, &mut frames);
        }
        // A failure the batch did not report belongs to no later frame.
        self.failures.clear();
        self.failures_prescanned = false;
        frames
    }

    /// Apply one event to the mirror and return the session events in emit
    /// order. Coalesced mode: `message_update` frames park (single slot; the
    /// same stream update kind merges delta text, a kind switch replaces; a
    /// block-end kind flushes instead of superseding); any other emitted
    /// frame is preceded by the flushed parked update in the returned Vec.
    pub fn translate(&mut self, event: &AgentEvent) -> Vec<SessionEvent> {
        let mut out = Vec::new();
        self.translate_into(event, &mut out);
        out
    }

    fn translate_into(&mut self, event: &AgentEvent, out: &mut Vec<SessionEvent>) {
        match event {
            AgentEvent::Snapshot(snapshot) => self.reset(snapshot, out),
            // A run start is followed by its own TurnStart.
            AgentEvent::RunStart { inputs } => {
                self.flush_into(out);
                self.mirror.run = Some(inputs.clone());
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
                self.turn_error = None;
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
            AgentEvent::MessageEnd { entry } if self.placed_entries.contains(&entry.id) => {
                // A submission's placed entry opens the wire's next run
                // (TS order, [`Self::run_start_first`]): its frames go out
                // ahead of the run start even though the run end streamed
                // this message's entry first.
                self.shown_message(entry, out);
                self.message_end(entry, out);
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
            }
            // A nested call (a `codemode` script's `read`, ...) is part of the
            // call that made it, which reports it in its own output and
            // result: the wire's tool frames are the model's calls only.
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
                // The wait ended and the next attempt starts; the episode
                // stays open until an answer settles or the turn ends.
                self.flush_into(out);
                self.mirror.retry = None;
            }
            AgentEvent::AgentChanged { agent } => self.mirror.agent = agent.clone(),
            AgentEvent::UsageChanged { usage } => self.mirror.usage = usage.clone(),
            AgentEvent::TaskFailed {
                task_id,
                kind,
                message,
            } => self.report_failed(*task_id, kind, message),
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
                    reason: wire_reason(*reason),
                    custom_instructions,
                });
            }
            AgentEvent::CompactionEnd { task_id, reason } => {
                self.compaction_end(*task_id, *reason, out);
            }
            AgentEvent::Submission { record } => {
                self.summary_write(record, out);
                // The submission places its entry: its `MessageEnd` goes
                // out ahead of the run start (TS order,
                // [`Self::run_start_first`]), wherever the entry is appended.
                if let Some(entry) = record.state.entry() {
                    self.placed_entries.push(entry);
                }
            }
            AgentEvent::DeferredPoll { .. } => {}
        }
    }

    /// A failed turn needs a separate error only if there was no answer
    /// or if the failure followed the answer's tool calls.
    fn turn_end(&mut self) -> SessionEvent {
        let mut error = self.turn_error.take();
        let turn = &self.run_messages[self.turn_from..];
        let answer = turn_answer(turn).inspect(|answer| {
            // A settled answer (not a tool-use turn) leaves no separate error.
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
        match self.tool_mut(call_id) {
            Some(running) => *running = tool,
            None => self.mirror.tools.push(tool),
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
        // A failed attempt that left no entry: its partial is gone, and
        // the next attempt starts a new message.
        self.mirror.partial = None;
        let max_attempts = self.max_attempts();
        self.mirror.retry = Some(MirrorRetry {
            attempt,
            max_attempts,
            retry_at_ms: unix_ms(at),
            error: error_message.to_owned(),
        });
        self.record_retry(error_message);
        // The wait (TS `delayMs`): pi-durable draws it once per retry (full
        // jitter under the policy's ladder step, never shorter than the
        // server's Retry-After) and commits its end as `at`, so the wire
        // carries what is left of it from now.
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

    /// The failed close of an open retry episode at the turn's end (TS
    /// `auto_retry_end {success: false, attempt, finalError}`).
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

    /// A provider runtime wire event (the backup-switch `auto_retry_*`
    /// vocabulary and the serving server's prompt progress, neither of which
    /// the durable Harness itself emits): flushed after any parked update,
    /// like the harness's own retry frames. A switch joins the open retry
    /// episode; a successful switch's end closes it.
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

    /// A wire `auto_retry_end` frame (TS `AutoRetryEnd`).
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

    /// A settled assistant message inside an open retry episode: a failed
    /// attempt records its error (a retry or the turn's end follows), a
    /// settled answer closes the episode recovered, and an abort leaves it
    /// to the turn's end.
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

    /// The parked `message_update` (built from the CURRENT partial), if any;
    /// called by the worker's 50 ms timer and at stream end.
    pub fn flush(&mut self) -> Option<SessionEvent> {
        let parked = self.parked.take()?;
        self.update_frame(parked)
    }

    /// The partial's output tokens for the frame of `update`: counted at a
    /// block end or whole-message change, else when the last count ended
    /// [`OUTPUT_COUNT_INTERVAL`] ago, or was none or zero (the first frame
    /// with output carries its count: a view times its first token by
    /// it); `None` between. The interval runs from a count's end, so a
    /// count that takes long (a very large partial) still leaves it free
    /// between two counts.
    fn update_frame(&mut self, update: StreamUpdate) -> Option<SessionEvent> {
        let partial = self.mirror.partial.as_ref()?;
        let due = self
            .counted
            .is_none_or(|(at, tokens)| tokens == 0 || at.elapsed() >= self.count_interval);
        let output_tokens = due.then(|| {
            let tokens = partial_output_tokens(partial);
            self.counted = Some((Instant::now(), tokens));
            tokens
        });
        Some(SessionEvent::MessageUpdate {
            message: assistant_wire_message(partial)?,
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
        self.parked = None;
        self.ended_blocks.clear();
        self.counted = None;
        self.turn_error = None;
        self.summaries.clear();
        self.placed_entries.clear();
        // A snapshot replaces the conversation's state: an episode it
        // interrupted closes with no frame (the snapshot's own retry state
        // stands for it).
        self.retry_episode = None;
        if !self.failures_prescanned {
            self.failures.clear();
        }
        // An end held for an outcome row may never see it (the row may be
        // in the events the snapshot replaces): it ends now, with no row.
        for (_, reason) in std::mem::take(&mut self.held_ends) {
            out.push(crate::compaction::compaction_end_unsuccessful(
                wire_reason(reason),
                false,
                None,
                None,
                None,
            ));
        }
        self.end_lost_placements(out);
    }

    /// End, as unsuccessful, each placing compaction whose summary write
    /// left the inbox with no settlement: no later event settles it.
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
            out.push(crate::compaction::compaction_end_unsuccessful(
                wire_reason(placing.reason),
                false,
                None,
                None,
                None,
            ));
        }
    }

    fn tool_mut(&mut self, call_id: &str) -> Option<&mut RunningTool> {
        self.mirror
            .tools
            .iter_mut()
            .find(|tool| tool.call_id == call_id)
    }

    /// The running tool of `call_id`, pushed from `placeholder` when unseen.
    fn tool_entry_or_push(
        &mut self,
        call_id: &str,
        placeholder: impl FnOnce() -> RunningTool,
    ) -> &mut RunningTool {
        if !self.mirror.tools.iter().any(|tool| tool.call_id == call_id) {
            self.mirror.tools.push(placeholder());
        }
        self.tool_mut(call_id)
            .expect("the tool of the call was pushed above")
    }

    fn emit_message_end(&mut self, message: AgentMessage, out: &mut Vec<SessionEvent>) {
        self.run_messages.push(message.clone());
        out.push(SessionEvent::MessageEnd { message });
    }

    fn message_start(&mut self, message: &Message, out: &mut Vec<SessionEvent>) {
        // Other roles go out from their paired `MessageEnd`, which carries the
        // entry and its kind.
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
            // A block end or a whole replacement is a boundary: it closes
            // the parked update against the old content and always recounts
            // the new content.
            let whole = matches!(change, MessageChange::Message { .. });
            let boundary = matches!(change, MessageChange::Block { .. }) || whole;
            // A block end flushes only against live content; a whole
            // replacement flushes even with no partial (its update
            // establishes one).
            if boundary && (whole || self.mirror.partial.is_some()) {
                self.flush_into(out);
                self.counted = None;
            }
            let Some(update) = self.apply_change(change, usage) else {
                continue;
            };
            // A boundary frame always goes out; a delta parks in Coalesced
            // mode (single slot; the caller flushes on a timer).
            if !boundary && self.mode == CoalesceMode::Coalesced {
                self.park(update);
            } else {
                out.extend(self.update_frame(update));
            }
        }
    }

    /// Apply a change and project it in one pass. Only a whole replacement
    /// can establish a partial; a delta still goes out if its slot is absent.
    fn apply_change(&mut self, change: &MessageChange, usage: Usage) -> Option<StreamUpdate> {
        // A block start inserts its block at `content_index` (clamped to the
        // end) of the partial's content.
        let mut start = |index: usize, block: &AssistantContentBlock, update| {
            let content = &mut self.mirror.partial.as_mut()?.content;
            content.insert(index.min(content.len()), block.clone());
            Some(update)
        };
        // The change's block at `content_index`, if the partial has a slot
        // there: [`slot_delta`] settles the slot, `update` the frame to go out.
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
                Self::slot_delta(
                    &mut self.mirror.partial,
                    *content_index,
                    |block| match block {
                        AssistantContentBlock::Text(text) => Some(text),
                        AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => {
                            None
                        }
                    },
                    |text: &mut eukhe_types::pi_ai::TextContent| {
                        text.text = format!("{}{delta}", text.text).into();
                    },
                )?;
                Some(StreamUpdate::TextDelta {
                    delta: delta.clone(),
                })
            }
            MessageChange::ThinkingDelta {
                content_index,
                delta,
            } => {
                Self::slot_delta(
                    &mut self.mirror.partial,
                    *content_index,
                    |block| match block {
                        AssistantContentBlock::Thinking(thinking) => Some(thinking),
                        AssistantContentBlock::Text(_) | AssistantContentBlock::ToolCall(_) => None,
                    },
                    |thinking: &mut ThinkingContent| {
                        thinking.thinking = format!("{}{delta}", thinking.thinking).into();
                    },
                )?;
                Some(StreamUpdate::ThinkingDelta {
                    delta: delta.clone(),
                })
            }
            MessageChange::ToolcallDelta {
                content_index,
                path,
                delta,
            } => {
                Self::slot_delta(
                    &mut self.mirror.partial,
                    *content_index,
                    |block| match block {
                        AssistantContentBlock::ToolCall(call) => Some(call),
                        AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_) => None,
                    },
                    |call: &mut ToolCall| append_at(&mut call.arguments, path, delta),
                )?;
                Some(StreamUpdate::ToolcallDelta {
                    delta: delta.clone(),
                })
            }
            MessageChange::Block {
                content_index,
                block,
            } => {
                let content = &mut self.mirror.partial.as_mut()?.content;
                match content.get_mut(*content_index) {
                    Some(slot) => *slot = block.clone(),
                    None => content.push(block.clone()),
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

    /// Apply one delta of a streaming block: the slot at `index` of the
    /// partial's content, when it holds a block whose payload `as_block`
    /// yields, takes `extend`; the delta goes out whether or not the slot is
    /// there, and `None` says the partial itself is absent.
    fn slot_delta<P, E>(
        partial: &mut Option<AssistantMessage>,
        index: usize,
        as_block: fn(&mut AssistantContentBlock) -> Option<&mut P>,
        extend: E,
    ) -> Option<()>
    where
        E: FnOnce(&mut P),
    {
        let content = &mut partial.as_mut()?.content;
        if let Some(block) = content.get_mut(index).and_then(as_block) {
            extend(block);
        }
        Some(())
    }

    /// Park `update`: a delta of the parked kind merges into it, any other
    /// update replaces it.
    fn park(&mut self, update: StreamUpdate) {
        match (&mut self.parked, update) {
            (
                Some(StreamUpdate::TextDelta { delta: parked }),
                StreamUpdate::TextDelta { delta },
            )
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

    /// Immediate mode streams every assistant message to its end (TS agent
    /// loop: `message_start`, each block's start/delta/end, then
    /// `message_end`): the durable partial commits at most every 100 ms, so
    /// a fast answer settles before its last changes (or any partial)
    /// committed. The missing changes go out before the `message_end`; an
    /// unstreamed message starts empty.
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
            // A submission's placed entry: the run start's `message_start`
            // frames opened it already (`translate_into`), so its entry is
            // recorded without emitting (TS order).
        } else if kind == ASSISTANT_ENTRY.kind() {
            let message = entry
                .model
                .as_deref()
                .and_then(<[Message]>::first)
                .and_then(Message::as_assistant);
            if let Some(message) = message {
                // The message's last update carries its count.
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
            match eukhe_core::durable::compaction::compaction_summary_text(entry) {
                Ok(summary) => self.summaries.push(PlacedSummary {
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
                }),
                Err(error) => eprintln!(
                    "eukhe-daemon worker: compaction entry {} has malformed data: {error}",
                    entry.id
                ),
            }
        } else if kind == USER_ENTRY.kind() && self.suppressed_input_row() {
            // The input row entered just before its input: the row already
            // shows the user message (an injected custom turn).
        } else if kind != BASH_ENTRY.kind() && kind != BRANCH_SUMMARY_ENTRY.kind() {
            // Bash runs and branch summaries are shown by their features' own events.
            self.shown_message(entry, out);
        }
        self.mirror.entries.push(Arc::clone(entry));
    }

    /// Whether the last entry in the mirror is the legacy
    /// input row that stands for it (a model-less `eukhe.custom` row with
    /// `input: true`): the user frames are then the row's, already shown.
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
        let tool = self.tool_entry_or_push(call_id, || RunningTool {
            call_id: call_id.to_owned(),
            name: name.to_owned(),
            args: Value::Object(Map::new()),
            output: String::new(),
            details: None,
            started_at_ms: None,
        });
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
        // The entry's tool result, else its task's failure message (a
        // faulted or orphaned tool: commit order; a nested call's task
        // failure is never its parent's), else the bare fact. The result
        // carries its own `is_error`; a failure is an error.
        let result_entry = entry
            .and_then(|entry| entry.model.as_deref())
            .and_then(<[Message]>::first)
            .and_then(|message| match message {
                Message::ToolResult(result) => Some(result),
                Message::System(_) | Message::User(_) | Message::Assistant(_) => None,
            });
        let (result, is_error) = if let Some(result) = result_entry {
            (
                ToolOutput {
                    // A content block the wire cannot carry is logged; the
                    // end still settles the tool.
                    content: to_wire(&result.content).unwrap_or_default(),
                    details: result.details.clone().filter(|details| !details.is_null()),
                },
                result.is_error,
            )
        } else {
            // A faulted or orphaned tool: its tool task's failure (commit
            // order; a nested call's task failure is never its parent's),
            // else the bare fact.
            let message = self
                .failures
                .iter()
                .position(|failure| {
                    failure.kind == TOOL_TASK.definition().name()
                        && call
                            .task_id
                            .is_none_or(|task_id| task_id == failure.task_id)
                })
                .map_or_else(
                    || NO_RESULT_TEXT.to_owned(),
                    |index| self.failures.remove(index).message,
                );
            (
                ToolOutput {
                    content: vec![text_block(&message)],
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

    /// Record a task's failure for the frame that reports it: a
    /// generation failure is the turn's error; a tool's or a compaction's
    /// joins the kept failures. Outside a batch a failure follows the end
    /// it explains, so a failure is kept only when a later frame can still
    /// report it: a running tool's or a live compaction's; inside a batch
    /// ([`Self::translate_batch`]) the ends it explains are still ahead.
    fn report_failed(&mut self, task_id: TaskId, kind: &str, message: &str) {
        if kind == GENERATION_TASK.definition().name() {
            self.turn_error = Some(message.to_owned());
            return;
        }
        let reportable = if kind == TOOL_TASK.definition().name() {
            !self.failures_prescanned || !self.mirror.tools.is_empty()
        } else if kind == COMPACTION_TASK.definition().name() {
            self.failures_prescanned || self.mirror.compactions.iter().any(|(id, _)| *id == task_id)
        } else {
            false
        };
        if reportable {
            self.failures.push(Failure {
                task_id,
                kind: kind.to_owned(),
                message: message.to_owned(),
            });
        }
    }

    /// A committed non-assistant message: its pair, then the
    /// `compaction_end` an outcome row stands for (a reported overflow, or
    /// a held automatic end).
    fn shown_message(&mut self, entry: &EntryRecord, out: &mut Vec<SessionEvent>) {
        let Some(message): Option<AgentMessage> =
            entry_wire_message(entry).as_ref().and_then(to_wire)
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

    /// A reported overflow stands alone. Other outcome rows settle the
    /// oldest held `compaction_end` of the same reason, shaped like TS
    /// `_endCompactionUnsuccessfully`: a skip carries the row text with the
    /// `warning` severity, a failure the row text, a cancel `aborted` alone.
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
            if reason != WireCompactionReason::Overflow || outcome != OutcomeKind::Failed {
                return None;
            }
        } else {
            let index = self
                .held_ends
                .iter()
                .position(|(_, held)| wire_reason(*held) == reason)?;
            self.held_ends.remove(index);
        }
        let error_message = (!aborted).then(|| content_text(&row.content));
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
        // Its own summary, else the latest one placed (a summary placed
        // through a write submission names another task).
        let summary = self
            .summaries
            .iter()
            .position(|summary| summary.task_id == Some(task_id))
            .or_else(|| self.summaries.len().checked_sub(1))
            .map(|index| self.summaries.remove(index));
        let failure = self
            .failures
            .iter()
            .position(|failure| {
                failure.kind == COMPACTION_TASK.definition().name() && failure.task_id == task_id
            })
            .map(|index| self.failures.remove(index));
        if let Some(claim) = self
            .manual_claim
            .as_mut()
            .filter(|claim| claim.task_id == Some(task_id))
        {
            // The `compact` command reports its own run's end (the result
            // its response carries, or the abort).
            match claim.end_frame.take() {
                Some(frame) => {
                    out.push(frame);
                    self.manual_claim = None;
                }
                None => claim.ended = true,
            }
            return;
        }
        if summary.is_none() && reason != CompactionReason::Manual {
            // An automatic compaction that skipped, failed, or was aborted:
            // the observer's outcome row reports it (`outcome_end`),
            // its text the end's error message. One whose summary queued
            // behind a live run ends with that write (`summary_write`).
            self.held_ends.push((task_id, reason));
            return;
        }
        out.push(summary_end(
            reason,
            summary,
            failure.map(|failure| failure.message),
        ));
    }

    /// A compaction summary's write submission ([`summary_task_id`]).
    /// Queued in the commit its compaction ended in, the end waits for
    /// it; the write's settlement then sends that end: with the summary
    /// placed at the boundary, or as a skip when it went stale behind a
    /// later compaction. A summary placed without a waiting end (its end
    /// went out in the same commit, or the `compact` command reports it)
    /// leaves the pending summaries.
    fn summary_write(&mut self, record: &SubmissionRecord, out: &mut Vec<SessionEvent>) {
        let (SubmissionState::Write(write), Some(task_id)) = (
            &record.state,
            record.request_id.as_deref().and_then(summary_task_id),
        ) else {
            return;
        };
        let names = |(id, _): &(TaskId, CompactionReason)| *id == task_id;
        let places = |placing: &PlacingEnd| placing.task_id == task_id;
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
                if let Some(index) = self.placing.iter().position(places) {
                    let PlacingEnd { reason, .. } = self.placing.remove(index);
                    self.flush_into(out);
                    out.push(summary_end(reason, summary, None));
                }
            }
            WriteSubmission::Unanswered { .. } => {
                if let Some(index) = self.placing.iter().position(places) {
                    let PlacingEnd { reason, .. } = self.placing.remove(index);
                    self.flush_into(out);
                    out.push(crate::compaction::compaction_end_unsuccessful(
                        wire_reason(reason),
                        false,
                        Some(crate::compaction::durable::ALREADY_COMPACTED.to_owned()),
                        Some(ErrorSeverity::Warning),
                        None,
                    ));
                }
            }
        }
    }
}

/// The `compaction_end` of a compaction with its placed `summary`, or of
/// one without a summary: a manual run the `compact` command does not
/// report, with the `error_message` of its failure.
fn summary_end(
    reason: CompactionReason,
    summary: Option<PlacedSummary>,
    error_message: Option<String>,
) -> SessionEvent {
    // pi-durable re-issues the request after a summarized overflow
    // compaction.
    let will_retry = reason == CompactionReason::Overflow && summary.is_some();
    let error_message = error_message.filter(|_| summary.is_none());
    SessionEvent::CompactionEnd {
        reason: wire_reason(reason),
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

/// The wire form of a durable compaction reason.
fn wire_reason(reason: CompactionReason) -> WireCompactionReason {
    match reason {
        CompactionReason::Manual => WireCompactionReason::Manual,
        CompactionReason::Threshold => WireCompactionReason::Threshold,
        CompactionReason::Overflow => WireCompactionReason::Overflow,
    }
}

/// A `compaction_outcome` row's details.
#[derive(serde::Deserialize)]
struct OutcomeDetails {
    #[serde(default)]
    reported: Value,
    #[serde(default)]
    outcome: Option<OutcomeKind>,
    #[serde(default)]
    reason: Option<WireCompactionReason>,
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

/// The details of a `compaction_outcome` row; `None` for any other row.
fn outcome_details(row: &CustomMessage) -> Option<OutcomeDetails> {
    if row.custom_type != COMPACTION_OUTCOME_CUSTOM_TYPE {
        return None;
    }
    OutcomeDetails::deserialize(row.details.as_ref()?).ok()
}

/// The text of a custom message's content: the string, or every block's
/// text run together.
fn content_text(content: &UserContent) -> String {
    match content {
        UserContent::Text(text) => text.clone(),
        UserContent::Blocks(blocks) => blocks.iter().filter_map(UserContentBlock::text).collect(),
    }
}

/// `refine_complete` of a committed refinement audit row: every applied
/// refinement (the `refine` command, `/refine`, a kernel-requested
/// boundary refinement, the compact-trigger auto-refine) commits one
/// `eukhe.refinement` custom-state row carrying the `RefinementResult`.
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

/// `message_start` of a streamed assistant message.
fn start_frame(message: &AssistantMessage) -> Option<SessionEvent> {
    Some(SessionEvent::MessageStart {
        message: assistant_wire_message(message)?,
        assistant_message_event: Some(StreamUpdate::Start),
    })
}

/// Output tokens of a streaming partial under its model's tokenizer: its
/// text, visible thinking (a redacted block's payload is not text the
/// model wrote) and tool calls (name and JSON arguments).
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

/// One text content block.
fn text_block(text: &str) -> UserContentBlock {
    UserContentBlock::Text(TextContent {
        text: text.into(),
        text_signature: None,
        cache_breakpoint: None,
        rest: Map::new(),
    })
}

/// The changes that carry the streamed `partial` to the settled `message`:
/// a block the partial lacks starts (empty), its text or thinking follows
/// as one delta, and every block that changed, or whose end has not gone
/// out (`ended`), ends in its settled form. A partial that does not lead
/// to the message (more blocks, a block of another kind, a text the
/// settled one does not extend) is replaced whole.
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
                let mut started = block.clone();
                match &mut started {
                    AssistantContentBlock::Text(text) => text.text = "".into(),
                    AssistantContentBlock::Thinking(thinking) => thinking.thinking = "".into(),
                    AssistantContentBlock::ToolCall(call) => call.arguments.clear(),
                }
                changes.push(match block {
                    AssistantContentBlock::Text(_) => MessageChange::TextStart {
                        content_index,
                        block: started.clone(),
                    },
                    AssistantContentBlock::Thinking(_) => MessageChange::ThinkingStart {
                        content_index,
                        block: started.clone(),
                    },
                    AssistantContentBlock::ToolCall(_) => MessageChange::ToolcallStart {
                        content_index,
                        block: started.clone(),
                    },
                });
                started
            }
        };
        let rest = match (&streamed, block) {
            (AssistantContentBlock::Text(streamed), AssistantContentBlock::Text(settled)) => {
                settled.text.strip_prefix(streamed.text.as_ref())
            }
            (
                AssistantContentBlock::Thinking(streamed),
                AssistantContentBlock::Thinking(settled),
            ) => settled.thinking.strip_prefix(streamed.thinking.as_ref()),
            // A call's arguments arrive whole with its end.
            (AssistantContentBlock::ToolCall(_), AssistantContentBlock::ToolCall(_)) => Some(""),
            _ => None,
        };
        let Some(rest) = rest else {
            return whole();
        };
        if !rest.is_empty() {
            let delta = rest.to_owned();
            changes.push(match block {
                AssistantContentBlock::Thinking(_) => MessageChange::ThinkingDelta {
                    content_index,
                    delta,
                },
                AssistantContentBlock::Text(_) | AssistantContentBlock::ToolCall(_) => {
                    MessageChange::TextDelta {
                        content_index,
                        delta,
                    }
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

/// Append `delta` to the string at `path` inside tool-call arguments.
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

/// Apply one output change of a running tool.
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

/// Drop `units` UTF-16 code units from the front, never splitting a char (a
/// count ending inside a surrogate pair drops the whole char).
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

/// The kernel-start loader note: `details.message` of a `starting` status.
fn starting_note(details: Option<&Value>) -> Option<&str> {
    let details = details?;
    if details.get("status").and_then(Value::as_str) != Some("starting") {
        return None;
    }
    details.get("message").and_then(Value::as_str)
}

/// The turn's answer: its last assistant message with the tool results
/// that follow it in the turn.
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

/// The arguments of tool call `call_id` in the partial or the latest
/// assistant entry that made it, else `{}`.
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
                entry
                    .model
                    .as_deref()
                    .and_then(<[Message]>::first)
                    .and_then(Message::as_assistant)
                    .and_then(find)
            })
        })
        .unwrap_or_else(|| Value::Object(Map::new()))
}

/// Milliseconds from `from` until `at` (Unix ms), never negative.
fn retry_delay_ms(at: f64, from: f64) -> u64 {
    unix_ms(at - from)
}

/// Now, in Unix milliseconds.
fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0)
}

/// A Unix-ms instant in whole milliseconds (a negative or non-finite one
/// reads as 0).
fn unix_ms(at: f64) -> u64 {
    Duration::try_from_secs_f64(at.max(0.0) / 1000.0)
        .map_or(0, |at| u64::try_from(at.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
#[path = "translator/tests.rs"]
mod tests;

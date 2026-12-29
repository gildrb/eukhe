use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_chord::context::Context;
use eukhe_chord::delta::{Draft, DraftItem};
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_types::pi_ai::{
  AssistantMessage, Message, StopReason, ToolCall, UserContent, UserMessage,
};

use super::decide::{round_end, Ending, RoundEnd, Rounds};
use super::{
  failed, limits, GenerationCheckpoint, GenerationInput, GenerationResult, Next, Replies, Request,
  Runtime,
};
use crate::entries::{ASSISTANT_ENTRY, DROP_ENTRY, RESET_ENTRY};
use crate::harness::agent::add_tools;
use crate::harness::inbox::{
  append_input, apply_boundary, prepare_boundary, BoundaryAt, PlacedInput, QueueModes,
};
use crate::harness::live::run::{append_assistant, create_generation, hand_over, timestamp};
use crate::harness::live::{child_draft, end_run, ToolSlot, ToolSlotStatus, LIVE_DOC};
use crate::harness::registry::{RosterChange, RosterFixed};
use crate::harness::tool::{
  append_tool_result, harness_error, ToolResultMeta, ToolTaskInput, ToolTaskResult,
};
use crate::harness::types::{GenerationHooks, ToolControl, ToolExecutionMode, YieldContinuation};
use crate::session::{SessionResult, Tx};
use crate::tasks::AnyTask;
use crate::types::{
  ContextEdit, ContextEditAction, ConversationId, DocumentReaderExt, EntryDraft, EntryHead,
  EntryId, JoinPolicy, SubmissionSettlement, TaskId, TaskOptions, TaskOutcome, TaskOwnership,
  TypedEntryDraft,
};

pub(super) fn queue_modes(runtime: &Runtime) -> QueueModes {
  let settings = runtime.settings();
  QueueModes {
    steering_mode: settings.steering_mode,
    follow_up_mode: settings.follow_up_mode,
  }
}

fn completed(entry_id: EntryId) -> Next {
  Next::Terminal {
    outcome: TaskOutcome::Completed {
      result: GenerationResult { entry_id },
    },
  }
}

pub(super) async fn read_calls(
  runtime: &Runtime,
  assistant: EntryId,
  call_ids: &[String],
  cx: &Context,
) -> SessionResult<Vec<ToolCall>> {
  let entry = runtime.typed_entry(&ASSISTANT_ENTRY, assistant, cx).await?;
  let message = entry
    .as_ref()
    .and_then(|entry| entry.model.as_deref())
    .and_then(|model| model.first())
    .and_then(Message::as_assistant);
  let Some(message) = message else {
    return Ok(Vec::new());
  };

  let mut by_id = HashMap::new();
  for call in message.tool_calls() {
    by_id.entry(call.id.as_str()).or_insert(call);
  }

  Ok(
    call_ids
      .iter()
      .filter_map(|id| by_id.get(id.as_str()).copied())
      .cloned()
      .collect(),
  )
}

async fn create_tool_task(
  tx: &Tx,
  tool: &AnyTask,
  generation: TaskId,
  assistant: EntryId,
  call_id: String,
) -> SessionResult<TaskId> {
  tx.create_task(
    tool.as_definition_ref(),
    to_json(&ToolTaskInput::Model { assistant, call_id })?,
    TaskOptions {
      ownership: TaskOwnership::Task {
        task_id: generation,
      },
      conversation_id: None,
      background: None,
      abandon_on_restart: None,
    },
  )
  .await
}

pub(super) async fn start_next_call(
  runtime: &Runtime,
  assistant: EntryId,
  tools: Vec<TaskId>,
  next: String,
  rest: Vec<String>,
  warning: Option<Box<EntryDraft>>,
  cx: &Context,
) -> SessionResult<()> {
  let conversation_id = runtime.conversation_id();
  let generation = runtime.task_id().erase();
  let tool = runtime.registry().builtins().tool.clone();
  runtime
    .commit(
      move |tx, _current| async move {
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        let task_id = create_tool_task(&tx, &tool, generation, assistant, next.clone()).await?;
        if let Some(slots) = child_draft(&live, "tools")? {
          for index in 0..slots.len()? {
            let Some(slot) = slots.get(index)?.and_then(DraftItem::into_draft) else {
              continue;
            };
            let call_id = slot.get("callId")?;
            let same_call = call_id
              .as_ref()
              .and_then(|item| item.as_value())
              .and_then(|value| value.as_str())
              == Some(next.as_str());
            let matches = same_call && slot.get("taskId")?.is_none();
            if matches {
              slot.set("taskId", to_json(&task_id)?)?;
              break;
            }
          }
        }
        let mut tools = tools;
        tools.push(task_id);
        Ok(Some(Next::Waiting {
          checkpoint: GenerationCheckpoint::Tools {
            assistant,
            tools,
            pending: rest,
            warning,
          },
          on: vec![task_id],
          policy: JoinPolicy::AllSettled,
        }))
      },
      cx,
    )
    .await
}

pub(super) fn output_limit(tokens: u64) -> String {
  if tokens == 0 {
    "the output limit".to_owned()
  } else {
    format!("the {tokens}-token output limit")
  }
}

async fn truncated_rows(
  runtime: &Runtime,
  message: &AssistantMessage,
  cx: &Context,
) -> SessionResult<Vec<EntryDraft>> {
  if message.stop_reason != StopReason::Length {
    return Ok(Vec::new());
  }
  let warning = format!(
    "Response hit the {}/{} output limit ({} tokens) and was truncated.",
    message.provider, message.model, message.usage.output
  );
  let api = runtime.hook_api();
  let rows: Arc<Mutex<Vec<EntryDraft>>> = Arc::default();
  runtime
    .hooks()
    .each(
      |hooks: &GenerationHooks| hooks.on_truncated.clone(),
      |hook| {
        let row = hook(&warning, &api, cx);
        let rows = Arc::clone(&rows);
        async move {
          row.await?.into_iter().for_each(|row| {
            rows
              .lock()
              .unwrap_or_else(PoisonError::into_inner)
              .push(row);
          });
          Ok(())
        }
      },
    )
    .await?;
  let rows = std::mem::take(&mut *rows.lock().unwrap_or_else(PoisonError::into_inner));
  Ok(rows)
}

pub(super) async fn retry_with_feedback(
  runtime: &Runtime,
  feedback: EntryDraft,
  cx: &Context,
) -> SessionResult<()> {
  let conversation = runtime.conversation_id();
  let task = runtime.task_id().erase();
  let generation = runtime.registry().builtins().generation.clone();
  runtime
    .commit(
      move |tx, current| async move {
        let live = tx.doc(&LIVE_DOC, conversation).await?;
        let entry = tx.append_entry(conversation, feedback).await?;
        let input = GenerationInput {
          feedback: Some(entry.id),
          ..current.input
        };
        let next = create_generation(&tx, &generation, conversation, to_json(&input)?).await?;
        hand_over(&live, task, next)?;
        live.delete("generation")?;
        Ok(Some(completed(entry.id)))
      },
      cx,
    )
    .await
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
  Final,
  Dropped,
  Update,
}

async fn continue_round(
  runtime: &Runtime,
  tx: &Tx,
  live: &Draft,
  rounds: Rounds,
  warning: Option<EntryDraft>,
) -> SessionResult<()> {
  let conversation = runtime.conversation_id();
  let feedback = if let Some(row) = warning {
    Some(tx.append_entry(conversation, row).await?.id)
  } else {
    None
  };
  let input = GenerationInput { rounds, feedback };
  let registry = runtime.registry();
  let generation = &registry.builtins().generation;
  let next = create_generation(tx, generation, conversation, to_json(&input)?).await?;
  hand_over(live, runtime.task_id().erase(), next)
}

pub(super) async fn answer(
  runtime: &Runtime,
  message: AssistantMessage,
  kind: Answer,
  warning: Option<EntryDraft>,
  cx: &Context,
) -> SessionResult<()> {
  let dropped = kind == Answer::Dropped;
  let update = kind == Answer::Update;
  let continuation = if !update && warning.is_none() {
    yield_continuation(runtime, &message, cx).await?
  } else {
    None
  };
  let warnings = if dropped {
    Vec::new()
  } else {
    truncated_rows(runtime, &message, cx).await?
  };
  let conversation_id = runtime.conversation_id();
  let task_id = runtime.task_id().erase();
  let generation = runtime.registry().builtins().generation.clone();
  let commit_runtime = runtime.clone();
  runtime
    .commit(
      move |tx, current| async move {
        let runtime = commit_runtime;
        let mut boundary = prepare_boundary(&tx, conversation_id, queue_modes(&runtime)).await?;
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        let entry = append_assistant(&tx, conversation_id, message).await?;
        if dropped {
          omit_reply(&tx, conversation_id, entry.id).await?;
        }
        for warning in warnings {
          tx.append_entry(conversation_id, warning).await?;
        }
        let result = completed(entry.id);
        let outcome = apply_boundary(
          &tx,
          &mut boundary,
          if update {
            BoundaryAt::PostTools
          } else {
            BoundaryAt::Final
          },
          timestamp(runtime.now()?)?,
        )
        .await?;
        if update && !outcome.reset {
          let run = live.child("run")?;
          run.set("replies", to_json(&Replies::Resume)?)?;
          outcome.join_run(&live, task_id)?;
          continue_round(&runtime, &tx, &live, current.input.rounds, warning).await?;
          live.delete("generation")?;
          return Ok(Some(result));
        }
        let quiet = outcome.users.is_empty() && !outcome.reset;
        if let Some(warning) = warning.filter(|_| quiet) {
          let feedback = tx.append_entry(conversation_id, warning).await?;
          live.child("run")?.delete("replies")?;
          let input = GenerationInput {
            feedback: Some(feedback.id),
            ..current.input
          };
          let next = create_generation(&tx, &generation, conversation_id, to_json(&input)?).await?;
          hand_over(&live, task_id, next)?;
          live.delete("generation")?;
          return Ok(Some(result));
        }
        if let Some(YieldContinuation {
          r#continue: content,
          origin,
        }) = continuation.filter(|_| quiet)
        {
          let input = PlacedInput {
            content,
            origin,
            entry: None,
          };
          append_input(&tx, conversation_id, input, timestamp(runtime.now()?)?).await?;
          live.child("run")?.delete("replies")?;
          let next =
            create_generation(&tx, &generation, conversation_id, JsonValue::object()).await?;
          hand_over(&live, task_id, next)?;
          live.delete("generation")?;
          return Ok(Some(result));
        }
        let settlement = if update {
          SubmissionSettlement::Unanswered {
            reason: "reset".to_owned(),
            detail: None,
          }
        } else {
          SubmissionSettlement::Done { answer: entry.id }
        };
        end_run(&tx, &live, task_id, &settlement)?;
        outcome
          .start_next(&tx, &generation, conversation_id, &live)
          .await?;
        Ok(Some(result))
      },
      cx,
    )
    .await
}

async fn omit_reply(
  tx: &Tx,
  conversation_id: ConversationId,
  target: EntryId,
) -> SessionResult<()> {
  tx.append_typed_entry(
    &DROP_ENTRY,
    conversation_id,
    TypedEntryDraft {
      edits: Some(vec![ContextEdit {
        target,
        action: ContextEditAction::Omit,
      }]),
      ..TypedEntryDraft::default()
    },
  )
  .await?;
  Ok(())
}

async fn yield_continuation(
  runtime: &Runtime,
  message: &AssistantMessage,
  cx: &Context,
) -> SessionResult<Option<YieldContinuation>> {
  let continuation: Arc<Mutex<Option<YieldContinuation>>> = Arc::default();
  let api = runtime.hook_api();
  runtime
    .hooks()
    .each(
      |hooks: &GenerationHooks| hooks.on_yield.clone(),
      |hook| {
        let pending = continuation
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .is_none()
          .then(|| hook(message, &api, cx));
        let continuation = Arc::clone(&continuation);
        async move {
          if let Some(pending) = pending {
            let next = pending.await?;
            *continuation.lock().unwrap_or_else(PoisonError::into_inner) = next;
          }
          Ok(())
        }
      },
    )
    .await?;
  let continuation = continuation
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .take();
  Ok(continuation)
}

pub(super) async fn start_tool_round(
  runtime: &Runtime,
  request: Request,
  message: AssistantMessage,
  calls: Vec<ToolCall>,
  visible: bool,
  warning: Option<EntryDraft>,
  cx: &Context,
) -> SessionResult<()> {
  let conversation_id = runtime.conversation_id();
  let offered: HashSet<String> = request.history.offered_tools(cx).await?;
  let tools = runtime.agent(cx).await?.tools.clone();
  let sequential = runtime.settings().tool_execution == ToolExecutionMode::Sequential
    || calls.iter().any(|call| {
      offered.contains(&call.name)
        && tools
          .iter()
          .find(|tool| tool.name == call.name)
          .and_then(|tool| tool.execution_mode)
          == Some(ToolExecutionMode::Sequential)
    });
  let generation = runtime.task_id().erase();
  let tool = runtime.registry().builtins().tool.clone();
  let truncated =
    (message.stop_reason == StopReason::Length).then(|| output_limit(message.usage.output));
  let commit_runtime = runtime.clone();
  runtime
    .commit(
      move |tx, _current| async move {
        let runtime = commit_runtime;
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        let entry = append_assistant(&tx, conversation_id, message).await?;
        if let Some(replies) = request.replies {
          live
            .child("run")?
            .set("replies", to_json(&replies.after_tools(visible))?)?;
        }
        let mut slots: Vec<ToolSlot> = Vec::new();
        let mut tools: Vec<TaskId> = Vec::new();
        let mut pending: Vec<String> = Vec::new();
        for call in &calls {
          let refused = if let Some(limit) = &truncated {
            Some(harness_error(
              "truncated",
              &format!(
                "Tool {} was not run: the reply hit {limit}, so its arguments \
                                 may be cut. Make the call again with complete arguments. For \
                                 large content, write a minimal version first, then extend it \
                                 with edits.",
                call.name
              ),
            ))
          } else if offered.contains(&call.name) {
            None
          } else {
            Some(harness_error(
              "tool_unavailable",
              &crate::harness::tool::tool_unavailable_message(
                &call.name,
                offered.iter().map(String::as_str),
              ),
            ))
          };
          if let Some(refused) = refused {
            let meta = ToolResultMeta {
              timestamp: runtime.now()?,
              duration_ms: None,
            };
            let result = append_tool_result(&tx, conversation_id, call, &refused, meta).await?;
            slots.push(slot(call, None, ToolSlotStatus::Done, Some(result.id)));
            continue;
          }
          if sequential && !tools.is_empty() {
            pending.push(call.id.clone());
            slots.push(slot(call, None, ToolSlotStatus::Pending, None));
            continue;
          }
          let task_id = create_tool_task(&tx, &tool, generation, entry.id, call.id.clone()).await?;
          tools.push(task_id);
          slots.push(slot(call, Some(task_id), ToolSlotStatus::Pending, None));
        }
        live.delete("generation")?;
        live.set("tools", to_json(&slots)?)?;
        let on = tools.clone();
        Ok(Some(Next::Waiting {
          checkpoint: GenerationCheckpoint::Tools {
            assistant: entry.id,
            tools,
            pending,
            warning: warning.map(Box::new),
          },
          on,
          policy: JoinPolicy::AllSettled,
        }))
      },
      cx,
    )
    .await
}

fn slot(
  call: &ToolCall,
  task_id: Option<TaskId>,
  status: ToolSlotStatus,
  entry: Option<EntryId>,
) -> ToolSlot {
  ToolSlot {
    call_id: call.id.clone(),
    name: call.name.clone(),
    task_id,
    status,
    output: None,
    dropped_bytes: None,
    dropped_lines: None,
    details: None,
    diagnostics: None,
    entry,
  }
}

#[expect(
  clippy::too_many_lines,
  reason = "one TS function, kept whole to read against it"
)]
pub(super) async fn finish_tool_round(
  runtime: &Runtime,
  assistant: EntryId,
  tools: Vec<TaskId>,
  rounds: Rounds,
  warning: Option<Box<EntryDraft>>,
  cx: &Context,
) -> SessionResult<()> {
  let conversation_id = runtime.conversation_id();
  let typed: Vec<TaskId<ToolTaskResult>> = tools
    .iter()
    .map(|id| TaskId::from_number(id.get()))
    .collect();
  let outcomes = runtime.outcomes(&typed, cx).await?;
  let mut controls: IndexMap<TaskId, Option<ToolControl>> = IndexMap::with_capacity(tools.len());
  controls.extend(tools.iter().zip(outcomes).map(|(id, outcome)| {
    let control = match outcome {
      TaskOutcome::Completed {
        result: ToolTaskResult::Model { control, .. },
      } => control,
      TaskOutcome::Completed {
        result: ToolTaskResult::Nested,
      }
      | TaskOutcome::Failed { .. }
      | TaskOutcome::Aborted { .. }
      | TaskOutcome::Orphaned { .. }
      | TaskOutcome::Faulted { .. } => None,
    };
    (*id, control)
  }));
  let live = runtime.snapshot(&LIVE_DOC, conversation_id, cx).await?;
  let slots: Vec<ToolSlot> = live
    .as_ref()
    .and_then(|live| live.get("tools"))
    .map(from_json)
    .transpose()?
    .unwrap_or_default();
  let results: Vec<EntryId> = slots.iter().filter_map(|slot| slot.entry).collect();
  let api = runtime.hook_api();
  runtime
    .hooks()
    .each(
      |hooks: &GenerationHooks| hooks.after_tools.clone(),
      |hook| hook(assistant, &results, &api, cx),
    )
    .await?;
  let control_of = |task_id: TaskId| controls.get(&task_id).and_then(Option::as_ref);
  let terminate = !slots.is_empty()
    && slots.iter().all(|slot| {
      slot
        .task_id
        .and_then(control_of)
        .is_some_and(|control| control.terminate)
    });
  let added: Vec<String> = controls
    .values()
    .filter_map(Option::as_ref)
    .flat_map(|control| control.add_tools.iter().flatten().cloned())
    .collect();
  let handoff = controls
    .values()
    .rev()
    .find_map(|control| control.as_ref().and_then(|control| control.handoff.clone()));
  let limits = limits(&runtime.settings(), 0);
  let control = terminate || handoff.is_some();
  let end = round_end(
    rounds,
    Ending {
      control,
      reset: false,
    },
    &limits,
  );
  let task_id = runtime.task_id().erase();
  let generation = runtime.registry().builtins().generation.clone();
  let commit_runtime = runtime.clone();
  runtime
    .commit(
      move |tx, _current| async move {
        let runtime = commit_runtime;
        let mut boundary = prepare_boundary(&tx, conversation_id, queue_modes(&runtime)).await?;
        if !added.is_empty() {
          if runtime.registry().roster().is_some() {
            return Err(
              RosterFixed {
                change: RosterChange::AddTools(added),
              }
              .into(),
            );
          }
          add_tools(&tx, conversation_id, &added).await?;
        }
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        let now = timestamp(runtime.now()?)?;
        if let Some(handoff) = handoff {
          let message = UserMessage {
            content: UserContent::Text(handoff),
            timestamp: now,
          };
          let entry = tx
            .append_typed_entry(
              &RESET_ENTRY,
              conversation_id,
              TypedEntryDraft {
                model: Some(vec![Message::User(message)]),
                head: Some(EntryHead::SelfEntry),
                ..TypedEntryDraft::default()
              },
            )
            .await?;
          boundary.head = Some(entry.id);
        }
        let at = if matches!(end, RoundEnd::Next(_)) {
          BoundaryAt::PostTools
        } else {
          BoundaryAt::Final
        };
        let outcome = apply_boundary(&tx, &mut boundary, at, now).await?;
        let end = if outcome.reset {
          round_end(
            rounds,
            Ending {
              control,
              reset: true,
            },
            &limits,
          )
        } else {
          end
        };
        let (settlement, failure) = match end {
          RoundEnd::Next(rounds) => {
            live.delete("tools")?;
            live.delete("nestedTools")?;
            outcome.join_run(&live, task_id)?;
            continue_round(&runtime, &tx, &live, rounds, warning.map(|row| *row)).await?;
            return Ok(Some(completed(assistant)));
          }
          RoundEnd::Stop => (SubmissionSettlement::Done { answer: assistant }, None),
          RoundEnd::Reset => (
            SubmissionSettlement::Unanswered {
              reason: "reset".to_owned(),
              detail: None,
            },
            None,
          ),
          RoundEnd::Capped => {
            let text = format!(
              "The run stopped at its tool round cap: {} rounds (maxToolRounds)",
              limits.max_rounds
            );
            let settlement = SubmissionSettlement::Unanswered {
              reason: "run_limit".to_owned(),
              detail: Some(to_json(&text)?),
            };
            (settlement, Some(text))
          }
        };
        end_run(&tx, &live, task_id, &settlement)?;
        outcome
          .start_next(&tx, &generation, conversation_id, &live)
          .await?;
        failure.map_or_else(
          || Ok(Some(completed(assistant))),
          |text| failed(text, "run_limit").map(Some),
        )
      },
      cx,
    )
    .await
}

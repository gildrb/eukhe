//! Final answers and tool rounds of `pi.generation` (TS `answer`,
//! `startToolRound`, `finishToolRound`, the sequential `tools` phase,
//! `readCalls`, `createToolTask`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::utils::transcript::get_current_tools;
use eukhe_chord::context::Context;
use eukhe_chord::delta::DraftItem;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, Message, StopReason, ToolCall, UserContent,
    UserMessage,
};

use super::decide::{round_end, Ending, RoundEnd, Rounds};
use super::{
    failed, limits, GenerationCheckpoint, GenerationInput, GenerationResult, Next, Request, Runtime,
};
use crate::entries::{UserData, ASSISTANT_ENTRY, DROP_ENTRY, RESET_ENTRY, USER_ENTRY};
use crate::harness::agent::add_tools;
use crate::harness::inbox::{apply_boundary, prepare_boundary, BoundaryAt, QueueModes};
use crate::harness::live::run::{
    append_assistant, create_generation, hand_over, start_run, timestamp,
};
use crate::harness::live::{child_draft, end_run, run_task_id, ToolSlot, ToolSlotStatus, LIVE_DOC};
use crate::harness::registry::{RosterChange, RosterFixed};
use crate::harness::tool::{
    append_tool_result, harness_error, ToolResultMeta, ToolTaskInput, ToolTaskResult,
};
use crate::harness::types::{
    ContextOptions, GenerationHooks, ToolControl, ToolExecutionMode, YieldContinuation,
};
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

/// The calls `call_ids` of the assistant entry, in the given order.
pub(super) async fn read_calls(
    runtime: &Runtime,
    assistant: EntryId,
    call_ids: &[String],
    cx: &Context,
) -> SessionResult<Vec<ToolCall>> {
    let entry = runtime.typed_entry(&ASSISTANT_ENTRY, assistant, cx).await?;
    let message = entry.and_then(|entry| {
        entry
            .model
            .as_ref()
            .and_then(|model| model.first().cloned())
    });
    let calls: Vec<ToolCall> = match message {
        Some(Message::Assistant(message)) => tool_calls(&message),
        Some(Message::System(_) | Message::User(_) | Message::ToolResult(_)) | None => Vec::new(),
    };
    Ok(call_ids
        .iter()
        .filter_map(|id| calls.iter().find(|call| &call.id == id).cloned())
        .collect())
}

fn tool_calls(message: &AssistantMessage) -> Vec<ToolCall> {
    message
        .content
        .iter()
        .filter_map(|content| match content {
            AssistantContentBlock::ToolCall(call) => Some(call.clone()),
            AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_) => None,
        })
        .collect()
}

/// A tool task for call `call_id`, owned by the generation.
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

/// Sequential round: start the next call and wait for it.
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
                let task_id =
                    create_tool_task(&tx, &tool, generation, assistant, next.clone()).await?;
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

/// The rows that show the warning of an answer that hit the output limit
/// and that the stop walk kept (laws/stop/cut.bend): one per
/// `on_truncated` handler, with the notice of a kept truncated turn. None
/// for a whole answer.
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
                    if let Some(row) = row.await? {
                        rows.lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push(row);
                    }
                    Ok(())
                }
            },
        )
        .await?;
    let rows = std::mem::take(&mut *rows.lock().unwrap_or_else(PoisonError::into_inner));
    Ok(rows)
}

/// A corrective continuation gets a new generation (and hence a fresh
/// request key) but keeps the run and its tool-round count. Appending the
/// feedback and retiring the partial are one cancellable commit.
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
                let next =
                    create_generation(&tx, &generation, conversation, to_json(&input)?).await?;
                hand_over(&live, task, next)?;
                live.delete("generation")?;
                Ok(Some(completed(entry.id)))
            },
            cx,
        )
        .await
}

/// A final answer; the final boundary places queued items (spec §6). The
/// first `onYield` continuation appends a user message and hands the run to
/// a successor generation, but only when the boundary selected no user item
/// and no reset. Otherwise the run's inputs settle `done`, and selected user
/// items start the next run. The rows of a kept truncated answer's warning
/// ([`truncated_rows`]) follow it in the commit. A `dropped` reply (a cut
/// reply the stop walk dropped, laws/stop/cut.bend) ends the run the same
/// way, but stays in the transcript only: a `pi.drop` entry omits it from
/// the model's context, and no warning row follows it.
pub(super) async fn answer(
    runtime: &Runtime,
    message: AssistantMessage,
    dropped: bool,
    warning: Option<EntryDraft>,
    cx: &Context,
) -> SessionResult<()> {
    let continuation = if warning.is_none() {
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
                // Queue modes are read on the Session line, when the boundary
                // is decided.
                let mut boundary =
                    prepare_boundary(&tx, conversation_id, queue_modes(&runtime)).await?;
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
                    BoundaryAt::Final,
                    timestamp(runtime.now()?)?,
                )
                .await?;
                if let Some(warning) =
                    warning.filter(|_| outcome.users.is_empty() && !outcome.reset)
                {
                    let feedback = tx.append_entry(conversation_id, warning).await?;
                    let input = GenerationInput {
                        feedback: Some(feedback.id),
                        ..current.input
                    };
                    let next =
                        create_generation(&tx, &generation, conversation_id, to_json(&input)?)
                            .await?;
                    hand_over(&live, task_id, next)?;
                    live.delete("generation")?;
                    return Ok(Some(result));
                }
                if let Some(YieldContinuation {
                    r#continue: content,
                    origin,
                }) = continuation
                {
                    if outcome.users.is_empty() && !outcome.reset {
                        let user = UserMessage {
                            content,
                            timestamp: timestamp(runtime.now()?)?,
                        };
                        tx.append_typed_entry(
                            &USER_ENTRY,
                            conversation_id,
                            TypedEntryDraft {
                                model: Some(vec![Message::User(user)]),
                                data: UserData { origin },
                                head: None,
                                edits: None,
                            },
                        )
                        .await?;
                        // A continuation is a new turn for the round cap and
                        // the loop guard (H4); its hook bounds continuations.
                        let next = create_generation(
                            &tx,
                            &generation,
                            conversation_id,
                            JsonValue::object(),
                        )
                        .await?;
                        hand_over(&live, task_id, next)?;
                        live.delete("generation")?;
                        return Ok(Some(result));
                    }
                }
                end_run(
                    &tx,
                    &live,
                    task_id,
                    &SubmissionSettlement::Done { answer: entry.id },
                )?;
                if !outcome.users.is_empty() {
                    start_run(&tx, &generation, conversation_id, &live, outcome.users).await?;
                }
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

/// The continuation of the first `onYield` hook that returns one, if any.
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

/// Append the tool-calling answer and start its tool round in one commit
/// (spec §8.3). A call to a tool the request did not offer gets its
/// `tool_unavailable` result here, and so does each call of a reply that
/// hit the output limit: its arguments may be cut, so it never runs and
/// its `truncated` result asks for it again (H4.1); every other call gets
/// a tool task owned by the generation, only the first one now when the
/// round is sequential. The generation then waits for them in its `tools`
/// phase, keeping the run.
#[expect(
    clippy::too_many_lines,
    reason = "one commit: the answer, each call's refusal or tool task, the slots"
)]
pub(super) async fn start_tool_round(
    runtime: &Runtime,
    request: Request,
    message: AssistantMessage,
    calls: Vec<ToolCall>,
    warning: Option<EntryDraft>,
    cx: &Context,
) -> SessionResult<()> {
    let conversation_id = runtime.conversation_id();
    let messages = match request.messages {
        Some(messages) => messages,
        None => {
            runtime
                .context(
                    conversation_id,
                    cx,
                    ContextOptions {
                        at: Some(request.cutoff),
                    },
                )
                .await?
                .messages
        }
    };
    let offered: HashSet<String> = get_current_tools(&messages)
        .into_iter()
        .map(|tool| tool.name)
        .collect();
    // Read as the round starts; a tool is resolved as its tool task resolves it.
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
        (message.stop_reason == StopReason::Length).then(|| match message.usage.output {
            0 => "the output limit".to_owned(),
            tokens => format!("the {tokens}-token output limit"),
        });
    let commit_runtime = runtime.clone();
    runtime
        .commit(
            move |tx, _current| async move {
                let runtime = commit_runtime;
                let live = tx.doc(&LIVE_DOC, conversation_id).await?;
                let entry = append_assistant(&tx, conversation_id, message).await?;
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
                        let result =
                            append_tool_result(&tx, conversation_id, call, &refused, meta).await?;
                        slots.push(slot(call, None, ToolSlotStatus::Done, Some(result.id)));
                        continue;
                    }
                    if sequential && !tools.is_empty() {
                        pending.push(call.id.clone());
                        slots.push(slot(call, None, ToolSlotStatus::Pending, None));
                        continue;
                    }
                    let task_id =
                        create_tool_task(&tx, &tool, generation, entry.id, call.id.clone()).await?;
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

/// The round's tools are terminal: apply their controls and either end the
/// run at the final boundary (`terminate`, `handoff`, a queued reset, the
/// round cap, or a loop) or hand it to the next generation at the
/// `postTools` boundary (spec §8.5, LAWS.bend H4).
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
    let mut controls: Vec<(TaskId, Option<ToolControl>)> = Vec::with_capacity(tools.len());
    for (id, outcome) in tools.iter().zip(outcomes) {
        let control = match outcome {
            // Version 1 results have no kind; every result a generation's round reads is a model-issued call's.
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
        // A JS `Map.set` of an existing key keeps its position.
        match controls.iter_mut().find(|(other, _)| other == id) {
            Some(existing) => existing.1 = control,
            None => controls.push((*id, control)),
        }
    }
    let live = runtime.snapshot(&LIVE_DOC, conversation_id, cx).await?;
    let slots: Vec<ToolSlot> = match live.as_ref().and_then(|live| live.get("tools")) {
        Some(tools) => from_json(tools)?,
        None => Vec::new(),
    };
    let results: Vec<EntryId> = slots.iter().filter_map(|slot| slot.entry).collect();
    let api = runtime.hook_api();
    runtime
        .hooks()
        .each(
            |hooks: &GenerationHooks| hooks.after_tools.clone(),
            |hook| hook(assistant, &results, &api, cx),
        )
        .await?;
    let control_of = |task_id: TaskId| {
        controls
            .iter()
            .find(|(id, _)| *id == task_id)
            .and_then(|(_, control)| control.as_ref())
    };
    // Every call of the round, including those answered without a task, must
    // ask to terminate.
    let terminate = !slots.is_empty()
        && slots.iter().all(|slot| {
            slot.task_id
                .and_then(control_of)
                .is_some_and(|control| control.terminate)
        });
    let added: Vec<String> = controls
        .iter()
        .filter_map(|(_, control)| control.as_ref())
        .flat_map(|control| control.add_tools.iter().flatten().cloned())
        .collect();
    // The last handoff in call order wins.
    let handoff = controls
        .iter()
        .rev()
        .find_map(|(_, control)| control.as_ref().and_then(|control| control.handoff.clone()));
    // A round that no control ends counts toward the cap. A round has no
    // deferred job: no time to wait. The end decides the boundary; a queued
    // reset that the boundary applies asks again.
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
                let mut boundary =
                    prepare_boundary(&tx, conversation_id, queue_modes(&runtime)).await?;
                if !added.is_empty() {
                    if runtime.registry().roster().is_some() {
                        return Err(RosterFixed {
                            change: RosterChange::AddTools(added),
                        }
                        .into());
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
                // Only a round that hands the run on stops at `postTools`.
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
                        if run_task_id(&live)? == Some(task_id) {
                            let inputs = live.child("run")?.child("inputs")?;
                            let users = outcome
                                .users
                                .iter()
                                .map(to_json)
                                .collect::<Result<Vec<_>, _>>()?;
                            inputs.push(users)?;
                        }
                        let feedback = match warning {
                            Some(row) => Some(tx.append_entry(conversation_id, *row).await?.id),
                            None => None,
                        };
                        let input = to_json(&GenerationInput { rounds, feedback })?;
                        let next =
                            create_generation(&tx, &generation, conversation_id, input).await?;
                        hand_over(&live, task_id, next)?;
                        return Ok(Some(completed(assistant)));
                    }
                    RoundEnd::Stop => (SubmissionSettlement::Done { answer: assistant }, None),
                    // The queued reset cut the run's context before an answer.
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
                if !outcome.users.is_empty() {
                    start_run(&tx, &generation, conversation_id, &live, outcome.users).await?;
                }
                match failure {
                    Some(text) => failed(text, "run_limit").map(Some),
                    None => Ok(Some(completed(assistant))),
                }
            },
            cx,
        )
        .await
}

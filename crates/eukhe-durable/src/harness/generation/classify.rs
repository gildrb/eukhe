//! Terminal reply classification and the transaction that advances the run.

use eukhe_ai::models::get_supported_thinking_levels;
use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_ai::utils::overflow::is_context_overflow;
use eukhe_ai::utils::retry::{
    is_retryable_assistant_error, is_stream_cut, repeated_lines, retry_wait, stalled_idle_ms,
    RetryDelay, RetryWait,
};
use eukhe_ai::utils::stream_failure::RepeatedLines;
use eukhe_bend::rules::infer_force::{self, Reply as ForceReply, Step as ForceStep};
use eukhe_chord::context::Context;
use eukhe_chord::json::to_json;
use eukhe_tokens::Tokenizer;
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, Model, ModelThinkingLevel, StopReason, ToolCall,
};

use super::decide::{
    after_reply, recover, retry_note, spends_stream, Act, Counts, Ended, Failure, Reply, Step,
    Stuck, CAPS, LEAK_NOTES, LENGTH_NOTES, REDIRECT_NOTES,
};
use super::deferred::{FailedPoll, PollFailure};
use super::leak::{scan, Leak, LeakParseError};
use super::note::{NoteCause, Recovery, RepeatedCall, RetryNote, ARGUMENTS_SHOWN};
use super::repeat::{canonical_arguments, rounds_in_a_row};
use super::round::{answer, output_limit, queue_modes, retry_with_feedback, start_tool_round};
use super::stop::{self, Cut, Facts, Pick};
use super::stream::Monitors;
use super::{
    cancel_job, end_failed_run, fail_model_error, failed, limits, live_generation, ms_f64, ms_u64,
    resolve_model, turns_model, ForcedToolError, GenerationCheckpoint, Next, Request, Runtime,
};
use crate::harness::compaction::select_cut;
use crate::harness::inbox::{prepare_boundary, Boundary};
use crate::harness::live::run::{append_assistant, create_compaction, CompactionInput};
use crate::harness::live::{LiveDeferred, LiveGeneration, LiveRetry, LIVE_DOC};
use crate::harness::tool::{append_tool_result, harness_error, ToolResultMeta};
use crate::harness::types::{
    CompactionPolicy, CompactionReason, ContextView, ConversationRetryPolicy, GenerationHooks,
};
use crate::session::{SessionError, SessionResult};
use crate::types::{JoinPolicy, SubmissionSettlement};

const DEFAULT_POLL_AFTER_MS: f64 = 5000.0;

enum Settlement {
    Retry { until: f64, streams: u32 },
    Fail(Boundary),
}

fn no_answer(message: &AssistantMessage) -> String {
    let thinking: usize = message
        .content
        .iter()
        .map(|content| match content {
            AssistantContentBlock::Thinking(thinking) => thinking.thinking.chars().count(),
            AssistantContentBlock::Text(_) | AssistantContentBlock::ToolCall(_) => 0,
        })
        .sum();
    let only = if thinking > 0 {
        format!(", only {thinking} characters of thinking")
    } else {
        String::new()
    };
    format!(
        "The model gave no answer: its reply (stop reason {}) has no text and no tool call{only}",
        message.stop_reason.as_str()
    )
}

fn call_names(calls: &[ToolCall]) -> String {
    let mut names = String::new();
    let mut separator = "";
    for call in calls {
        names.push_str(separator);
        names.push_str(&call.name);
        separator = ", ";
    }
    names
}

fn repeated_calls(calls: &[ToolCall]) -> Vec<RepeatedCall> {
    calls
        .iter()
        .map(|call| {
            let mut arguments = canonical_arguments(&call.arguments);
            if let Some((cut, _)) = arguments.char_indices().nth(ARGUMENTS_SHOWN) {
                arguments.truncate(cut);
                arguments.push('…');
            }
            RepeatedCall {
                tool: call.name.clone(),
                arguments,
            }
        })
        .collect()
}

fn length_limit(
    message: &AssistantMessage,
    lowered: Option<ModelThinkingLevel>,
    note: Option<(Recovery, u32)>,
    has_compacted: bool,
) -> String {
    let rows = match note {
        Some((Recovery::Length, row)) => row,
        Some(_) | None => 0,
    };
    let notes = rows.saturating_sub(u32::from(lowered.is_some()));
    let mut tried = Vec::new();
    if has_compacted {
        tried.push("compacting the context".to_owned());
    }
    if notes > 0 {
        tried.push(format!(
            "{notes} retries with a note to reason only about the next step"
        ));
    }
    if let Some(level) = lowered {
        tried.push(format!(
            "a retry at the lower thinking level {}",
            level.as_str()
        ));
    }
    let limit = output_limit(message.usage.output);
    let after = if tried.is_empty() {
        String::new()
    } else {
        format!(", again after {}", tried.join(", then "))
    };
    let no_answer = no_answer(message);
    format!(
        "{no_answer}. It hit {limit} while it was still reasoning{after}: \
                             use a different model or raise the model's max output tokens"
    )
}

/// The wait a retry of `message` draws under `policy`, or `None` when the
/// server's wait is above the cap: the refusal replaces the message's error
/// text and no retry is sent (H5).
fn retry_after(
    policy: &ConversationRetryPolicy,
    attempt: u32,
    message: &mut AssistantMessage,
) -> Option<f64> {
    let delay = RetryDelay {
        base_delay_ms: policy.base_delay_ms,
        max_agent_delay_ms: policy.max_agent_delay_ms,
    };
    match retry_wait(delay, attempt, message) {
        RetryWait::After(wait) => Some(wait),
        RetryWait::Refused { server_ms, cap_ms } => {
            let error = message.error_message.as_deref().unwrap_or_default();
            message.error_message = Some(RetryWait::refusal(server_ms, cap_ms, error));
            None
        }
    }
}

/// Whether a compaction can cut the request's context under `policy`: a
/// prefix `select_cut` picks, with the window of `model` when resolved.
fn can_cut(view: &ContextView, policy: &CompactionPolicy, model: Option<&Model>) -> bool {
    select_cut(
        view,
        policy,
        model.map_or(0, |model| model.context_window),
        &model.map_or_else(Tokenizer::unknown_model, model_tokenizer),
    )
    .is_some()
}

/// Classify a terminal provider message and commit the step it leads to
/// ([`after_reply`], LAWS.bend H4), clearing the partial.
#[expect(
    clippy::too_many_lines,
    reason = "one dispatch from final provider reply to committed step"
)]
pub(super) async fn classify(
    runtime: &Runtime,
    mut request: Request,
    mut message: AssistantMessage,
    monitors: Monitors,
    cx: &Context,
) -> SessionResult<()> {
    // An abort mark or close: the abort invocation or the reopened run
    // handles the committed state.
    runtime
        .signal()
        .throw_if_aborted()
        .map_err(SessionError::Aborted)?;
    let conversation_id = runtime.conversation_id();
    let task_id = runtime.task_id().erase();
    let attempt = request.attempt;
    let compacted = request.compacted;
    let has_compacted = compacted.is_some();
    let turn_ends_model = turns_model(message.stop_reason);
    let deferred = if message.stop_reason == StopReason::Deferred {
        message.deferred.take()
    } else {
        None
    };
    if turn_ends_model {
        if let Some(feedback) = monitors
            .decide(runtime, &message, |m| m.complete.as_ref())
            .await?
        {
            return retry_with_feedback(runtime, feedback, cx).await;
        }
    }
    if deferred.is_none() {
        let api = runtime.hook_api();
        runtime
            .hooks()
            .each(
                |hooks: &GenerationHooks| hooks.after_response.clone(),
                |hook| hook(&message, &api, cx),
            )
            .await?;
    }
    let mut calls = Vec::new();
    // The retry and compaction policies govern the next attempt, so they are
    // read now rather than pinned at preparation.
    let settings = runtime.settings();
    let can_compact = !has_compacted && settings.compaction.enabled;
    let polled = request.poll.take();
    // A failed fetch of a deferred job (H10): the job can still run, so a
    // new request would pay for the work two times. A retryable failure
    // below `retry.maxRetries` failures in a row polls the same job again,
    // after the retry policy's wait (never before the server's wait); any
    // other failure cancels the job, then fails the run.
    let mut repoll_wait = None;
    let mut cancelled = false;
    let deferred = match polled
        .as_ref()
        .filter(|_| message.stop_reason == StopReason::Error)
    {
        None => deferred,
        Some(poll) => {
            let failure = PollFailure {
                retryable: settings.retry.enabled && is_retryable_assistant_error(&message),
                failures: poll.failures,
            };
            repoll_wait = match failure.next(settings.retry.max_retries) {
                FailedPoll::Repoll => retry_after(&settings.retry, poll.failures + 1, &mut message),
                FailedPoll::Cancel => None,
            };
            if repoll_wait.is_none() {
                cancel_job(runtime, &request.model, &poll.handle).await?;
                cancelled = true;
            }
            repoll_wait.map(|_| poll.handle.clone())
        }
    };
    // The overflow text a compaction of the length ladder fails with.
    let mut shrink = None;
    // A cut reply the stop walk dropped: the run ends, the reply out of
    // the model's context and with no warning (laws/stop/cut.bend).
    let mut dropped = false;
    let (reply, cause) = if let Some(handle) = &deferred {
        (Reply::Deferred(handle), None)
    } else if cancelled {
        (
            Reply::Error {
                retryable: false,
                noted: false,
            },
            None,
        )
    } else if turn_ends_model {
        calls = message.tool_calls().cloned().collect();
        // Tool calls leaked as text (H4.8): a reply with no tool call has
        // each text block scanned for tool-call markup.
        let mut leaked = Vec::new();
        let mut broken = None;
        if calls.is_empty() {
            for (index, content) in message.content.iter().enumerate() {
                match content {
                    AssistantContentBlock::Text(text) => match scan(&text.text) {
                        Leak::None => {}
                        Leak::Calls {
                            markup,
                            calls,
                            text,
                        } => leaked.push((index, markup, calls, text)),
                        Leak::Broken { markup, reason } => {
                            broken = Some((markup, reason));
                            break;
                        }
                    },
                    AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => {}
                }
            }
        }
        // The leak and the calls read the request's context: the tools it
        // offered, the rounds before.
        if broken.is_none() && !leaked.is_empty() {
            let offered = request.history.offered_tools(cx).await?;
            let unknown = leaked.iter().find_map(|(_, markup, calls, _)| {
                calls
                    .iter()
                    .find(|call| !offered.contains(&call.name))
                    .map(|call| {
                        (
                            *markup,
                            LeakParseError::UnknownTool {
                                name: call.name.clone(),
                            },
                        )
                    })
            });
            if unknown.is_some() {
                broken = unknown;
            } else {
                // Every leaked call parsed and names an offered tool: the
                // calls are rebuilt, and the markup leaves the text.
                for (index, _, leaked_calls, text) in leaked {
                    if let Some(AssistantContentBlock::Text(block)) = message.content.get_mut(index)
                    {
                        block.text = text.into();
                    }
                    for call in leaked_calls {
                        calls.push(ToolCall {
                            id: format!(
                                "leak_{}_{attempt}_{}",
                                request.history.cutoff,
                                calls.len()
                            ),
                            name: call.name,
                            arguments: call.arguments,
                            thought_signature: None,
                            namespace: None,
                        });
                    }
                }
                message.content.retain(|content| match content {
                    AssistantContentBlock::Text(text) => !text.text.trim().is_empty(),
                    AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => true,
                });
                message
                    .content
                    .extend(calls.iter().cloned().map(AssistantContentBlock::ToolCall));
                message.stop_reason = StopReason::ToolUse;
                if let Some(feedback) = monitors
                    .decide(runtime, &message, |m| m.complete.as_ref())
                    .await?
                {
                    return retry_with_feedback(runtime, feedback, cx).await;
                }
            }
        }
        let text = message.content.iter().any(|content| match content {
            AssistantContentBlock::Text(text) => !text.text.trim().is_empty(),
            AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => false,
        });
        let reply = Ended {
            text,
            calls: !calls.is_empty(),
        }
        .reply();
        // A reply with no tool call that hit the output limit: the window
        // the stop walk and the length ladder read (`Cut`): whether it ran
        // out, whether a compaction can run, and the level one below the
        // agent's in the model's ladder.
        let mut lower_level = None;
        let cut = if message.stop_reason == StopReason::Length && calls.is_empty() {
            let model = resolve_model(runtime, &request.model);
            let (window, catalog) = model
                .as_ref()
                .map_or((0, 0), |model| (model.context_window, model.max_tokens));
            let cuttable = can_compact
                && can_cut(
                    request.history.view(cx).await?.as_ref(),
                    &settings.compaction,
                    model.as_ref(),
                );
            let level = runtime.agent(cx).await?.thinking_level;
            lower_level = model.as_ref().and_then(|model| {
                let levels = get_supported_thinking_levels(model);
                let at = levels.iter().position(|supported| *supported == level)?;
                at.checked_sub(1)
                    .and_then(|below| levels.get(below).copied())
            });
            let usage = &message.usage;
            Some(Cut {
                window,
                catalog,
                prompt: usage.prompt_tokens(),
                output: usage.output,
                cuttable,
                lower: lower_level.is_some(),
            })
        } else {
            None
        };
        // A stuck reply gets its recovery (H4.8): the note of the request
        // counts the notes of each recovery in a row. A reply with no tool
        // call is a candidate stop: the stop Directors pick the recovery
        // that continues the run, or let the stop stand (`stop::walk`). A
        // cut reply with text and room left in the window stands: the
        // truncated reply is kept as the answer; with the window run out and
        // no compaction to make, it is dropped (laws/stop/cut.bend).
        let stuck = match reply {
            Reply::Calls => Some(Stuck::Calls {
                rounds: rounds_in_a_row(&request.history.view(cx).await?.messages, &calls),
            }),
            Reply::Text | Reply::Error { .. } => match stop::walk(Facts {
                cut,
                text,
                broken: broken.is_some(),
                pending: stop::pending(runtime, cx).await?,
            }) {
                Pick::Stands => None,
                Pick::Drops => {
                    dropped = true;
                    None
                }
                Pick::Goes(stuck) => Some(stuck),
            },
            Reply::Deferred(_) | Reply::Overflow { .. } => None,
        };

        // A failed reply fails before it is appended: the user sees why,
        // and a retry leaves it out of the next request's context and ends
        // that request with a note (H4.7).
        let (reply, cause, error) = match stuck {
            // The walk never lets a reply with no text stand (laws
            // `stop_empty_continues`, `stop_cut_empty_never_stands`). A
            // stop that stands with text is the answer, a kept cut reply
            // too: no note, no cause, no error, no further request (laws
            // `stop_stand_answers_once`, `stop_stand_sends_no_request`,
            // `stop_cut_kept_answers_once`; `stop_reply` in laws/stop.bend
            // models this match). A dropped cut reply ends the run the same
            // way (law `stop_cut_dropped_ends_the_run`); `answer` takes it
            // out of the model's context.
            None => match reply {
                Reply::Error { .. } => (
                    reply,
                    Some(NoteCause::NoAnswer { row: 0 }),
                    Some(no_answer(&message)),
                ),
                Reply::Text | Reply::Calls | Reply::Deferred(_) | Reply::Overflow { .. } => {
                    (reply, None, None)
                }
            },
            Some(stuck) => {
                let note = request.note.as_ref().and_then(|note| note.cause.recovery());
                let redo = Reply::Error {
                    retryable: false,
                    noted: true,
                };
                let quit = Reply::Error {
                    retryable: false,
                    noted: false,
                };
                match (stuck, recover(stuck, note, &CAPS)) {
                    (Stuck::Calls { .. }, Act::Run) => (Reply::Calls, None, None),
                    (Stuck::Calls { rounds }, Act::Redo { row }) => {
                        let names = call_names(&calls);
                        let repeated = repeated_calls(&calls);
                        let error = format!(
                            "The model made the same tool calls ({names}) with the same results \
                             {rounds} times in a row; the harness did not run them again"
                        );
                        let cause = NoteCause::Redirect {
                            calls: repeated,
                            rounds: rounds.get(),
                            row,
                        };
                        (redo, Some(cause), Some(error))
                    }
                    (Stuck::Calls { rounds }, Act::Quit) => {
                        let names = call_names(&calls);
                        let error = format!(
                            "The model made the same tool calls ({names}) with the same results \
                             {rounds} times in a row, after {REDIRECT_NOTES} redirect notes; the \
                             harness did not run them again"
                        );
                        (quit, None, Some(error))
                    }
                    // The ladder of a length stop the walk continued. A
                    // reply with text is one whose window ran out (law
                    // `stop_cut_full_compacts`): it fails, so the request
                    // after the compaction leaves its cut text out. Every
                    // rung of a reply with no text is quiet (no error on
                    // the reply, which the next request leaves out); only
                    // the last rung's end fails.
                    (Stuck::Thought { .. }, Act::Compact) => {
                        let (ended, error) = if text {
                            (
                                "before it finished its answer",
                                Some(
                                    "The model ran out of the context window before it finished \
                                     its answer; the harness compacts the context and asks again"
                                        .to_owned(),
                                ),
                            )
                        } else {
                            ("while it was still reasoning", None)
                        };
                        shrink = Some(format!(
                            "The model ran out of the context window {ended}, and compaction \
                             could not make room"
                        ));
                        (Reply::Overflow { cut: true }, None, error)
                    }
                    (Stuck::Thought { lower, .. }, Act::Redo { row }) => {
                        let cause = NoteCause::Length {
                            tokens: message.usage.output,
                            row,
                            cap: LENGTH_NOTES + u32::from(lower),
                            lowered: None,
                        };
                        (redo, Some(cause), None)
                    }
                    (Stuck::Thought { .. }, Act::Lower { row }) => {
                        let cause = NoteCause::Length {
                            tokens: message.usage.output,
                            row,
                            cap: row,
                            lowered: lower_level,
                        };
                        (redo, Some(cause), None)
                    }
                    (Stuck::Thought { .. }, Act::Quit) => {
                        let lowered = request.note.as_ref().and_then(RetryNote::lowered);
                        // The final length failure keeps the stop reason for ACP.
                        message.error_message =
                            Some(length_limit(&message, lowered, note, has_compacted));
                        (quit, None, None)
                    }
                    (Stuck::Leak, Act::Redo { row }) => match broken {
                        Some((markup, reason)) => {
                            let error = format!(
                                "The model wrote a tool call as {} markup in its text, and the \
                                 harness could not read it ({reason})",
                                markup.as_str()
                            );
                            let cause = NoteCause::Leaked {
                                markup: markup.as_str().to_owned(),
                                reason: reason.to_string(),
                                row,
                            };
                            (redo, Some(cause), Some(error))
                        }
                        None => (reply, None, None),
                    },
                    // At its cap a leak fails the run: markup is never an
                    // answer (law `rec_leak_notes_then_fails`).
                    (Stuck::Leak, Act::Quit) => {
                        let error = format!(
                            "The model kept writing tool calls as markup in its text after \
                             {LEAK_NOTES} leak notes in a row, and the harness could not read \
                             them"
                        );
                        (quit, None, Some(error))
                    }
                    (Stuck::Empty, Act::Redo { row }) => (
                        redo,
                        Some(NoteCause::NoAnswer { row }),
                        Some(no_answer(&message)),
                    ),
                    (Stuck::Empty, Act::Quit) => {
                        let no_answer = no_answer(&message);
                        let error = format!(
                            "{no_answer}, again after every empty note the harness sends in a row"
                        );
                        (quit, None, Some(error))
                    }
                    (Stuck::Leak | Stuck::Empty | Stuck::Thought { .. }, Act::Run)
                    | (
                        Stuck::Leak | Stuck::Calls { .. } | Stuck::Empty,
                        Act::Compact | Act::Lower { .. },
                    ) => (reply, None, None),
                }
            }
        };
        if let Some(error) = error {
            message.error_message = Some(error);
            message.stop_reason = StopReason::Error;
        }
        (reply, cause)
    } else if message.stop_reason == StopReason::Error && is_context_overflow(&message, None) {
        // An overflow is never retried: only a compaction can make the next
        // request fit.
        let cut = can_compact && {
            let model = resolve_model(runtime, &request.model);
            can_cut(
                request.history.view(cx).await?.as_ref(),
                &settings.compaction,
                model.as_ref(),
            )
        };
        (Reply::Overflow { cut }, None)
    } else {
        // A stream the repetition guard cut is noted (H4.7): its retry
        // names the repeated line in its note. So is a stream that stalled
        // (M3): its retry, sent at once, has a note and twice the idle
        // deadline.
        let cause = repeated_lines(&message)
            .map(|RepeatedLines { period, line }| NoteCause::Repeated { period, line })
            .or_else(|| stalled_idle_ms(&message).map(|idle_ms| NoteCause::Stalled { idle_ms }));
        let reply = Reply::Error {
            retryable: message.stop_reason == StopReason::Error
                && is_retryable_assistant_error(&message)
                && settings.retry.enabled,
            noted: cause.is_some(),
        };
        (reply, cause)
    };
    // A provider that gives the job's expiry with its handle sets the
    // job's deadline (H4.4).
    let deadline = deferred
        .as_ref()
        .and_then(|handle| handle.expires_at)
        .map_or(request.deadline, ms_f64);
    let sent_at = request.sent_at;
    // A transient cut of the provider stream ("terminated", a reset): its
    // own same-model budget (`model.streamRetries`) retries it with the
    // retry policy's backoff before the turn-failure path of
    // `retry.maxRetries` takes it.
    let stream_cut = is_stream_cut(&message);
    let at = Counts {
        attempt,
        notes: request.note.as_ref().map_or(0, |note| note.spent),
        streams: request.streams,
        waited: ms_u64(runtime.now()? - sent_at),
        compacted: has_compacted,
    };
    // A forced call judges each answer: one without the call is kept in the
    // transcript, any other calls it made get `not_run` results, and it is
    // asked again while retries remain, else it fails the run. Deferred,
    // failed, and overflowing replies go on as usual, and so does a reply
    // with no text and no tool call (H4.7): it is a failed reply.
    let forced = request.forced;
    if let Some(force) = request
        .force
        .as_ref()
        .filter(|_| matches!(reply, Reply::Text | Reply::Calls))
    {
        let tries = forced + 1;
        let reply = if calls.iter().any(|call| call.name == force.forced.tool) {
            ForceReply::Called
        } else {
            ForceReply::Missed
        };
        match infer_force::after(forced, force.escalation.retries, reply) {
            ForceStep::Called => {}
            step @ (ForceStep::Retry | ForceStep::Failed) => {
                let tool = &force.forced.tool;
                let skipped: Vec<_> = calls
                    .into_iter()
                    .map(|call| {
                        let text = format!(
                            "Tool {} was not run: this turn had to call {tool}",
                            call.name
                        );
                        (call, harness_error("not_run", &text))
                    })
                    .collect();
                let meta = ToolResultMeta {
                    timestamp: runtime.now()?,
                    duration_ms: None,
                };
                let error = (step == ForceStep::Failed).then(|| ForcedToolError::NotCalled {
                    tool: tool.clone(),
                    attempts: tries,
                });
                let commit_runtime = runtime.clone();
                return runtime
                    .commit(
                        move |tx, _current| async move {
                            let runtime = commit_runtime;
                            let boundary = match error {
                                Some(_) => Some(
                                    prepare_boundary(&tx, conversation_id, queue_modes(&runtime))
                                        .await?,
                                ),
                                None => None,
                            };
                            let live = tx.doc(&LIVE_DOC, conversation_id).await?;
                            append_assistant(&tx, conversation_id, message).await?;
                            for (call, result) in &skipped {
                                append_tool_result(&tx, conversation_id, call, result, meta)
                                    .await?;
                            }
                            let (Some(error), Some(boundary)) = (error, boundary) else {
                                live.delete("generation")?;
                                return Ok(Some(Next::Running {
                                    checkpoint: GenerationCheckpoint::Prepare {
                                        attempt,
                                        compacted,
                                        overflow: None,
                                        threshold: false,
                                        forced: tries,
                                        // The kept answer grows the context:
                                        // the next request is a new one.
                                        note: None,
                                        streams: request.streams,
                                    },
                                }));
                            };
                            end_failed_run(
                                &tx,
                                &runtime,
                                &live,
                                boundary,
                                &SubmissionSettlement::Unanswered {
                                    reason: "forced_tool".to_owned(),
                                    detail: Some(to_json(&error)?),
                                },
                            )
                            .await?;
                            failed(error.to_string(), "forced_tool").map(Some)
                        },
                        cx,
                    )
                    .await;
            }
        }
    }
    let max_wait_ms = ms_u64(deadline - sent_at);
    let reply_limits = limits(&settings, max_wait_ms);
    let streams = at.streams;
    let retry = match after_reply(at, reply, stream_cut, &reply_limits) {
        Step::Poll(handle) => {
            let handle = handle.clone();
            let wait = repoll_wait
                .unwrap_or_else(|| handle.poll_after_ms.unwrap_or(DEFAULT_POLL_AFTER_MS));
            let after = runtime.now()? + wait;
            let poll_at = after.max(
                polled
                    .as_ref()
                    .map_or(f64::NEG_INFINITY, |poll| poll.at + 1.0),
            );
            // A retried fetch counts one more failure in a row; a reply
            // that is still deferred sets the count to 0.
            let failures = repoll_wait
                .and(polled.as_ref())
                .map_or(0, |poll| poll.failures + 1);
            let model = request.model;
            let cutoff = request.history.cutoff;
            let force = request.force;
            let note = request.note;
            return runtime
                .commit(
                    move |tx, _current| async move {
                        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
                        let generation = LiveGeneration {
                            deferred: Some(LiveDeferred { poll_at }),
                            ..live_generation(attempt)
                        };
                        live.set("generation", to_json(&generation)?)?;
                        Ok(Some(Next::Running {
                            checkpoint: GenerationCheckpoint::Poll {
                                attempt,
                                compacted,
                                model,
                                cutoff,
                                handle,
                                poll_at,
                                sent_at,
                                deadline,
                                failures,
                                forced,
                                force,
                                note,
                                streams,
                            },
                        }))
                    },
                    cx,
                )
                .await;
        }
        Step::Fail(Failure::Polls) => {
            // The job may still run: cancel it before the run fails.
            if let Some(handle) = &deferred {
                cancel_job(runtime, &request.model, handle).await?;
            }
            let text = format!(
                "The model's deferred response was not ready by its deadline, {} s after the \
                 request",
                max_wait_ms / 1000
            );
            return fail_model_error(runtime, text, cx).await;
        }
        Step::Tools => {
            let warning = monitors
                .decide(runtime, &message, |m| m.review.as_ref())
                .await?;
            return start_tool_round(runtime, request, message, calls, warning, cx).await;
        }
        Step::Answer => {
            let warning = if dropped {
                None
            } else {
                monitors
                    .decide(runtime, &message, |m| m.review.as_ref())
                    .await?
            };
            return answer(runtime, message, dropped, warning, cx).await;
        }
        Step::Compact => {
            let text = shrink
                .or_else(|| message.error_message.clone())
                .unwrap_or_else(|| "Context overflow".to_owned());
            let compaction = runtime.registry().builtins().compaction.clone();
            let note = request.note;
            return runtime
                .commit(
                    move |tx, _current| async move {
                        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
                        append_assistant(&tx, conversation_id, message).await?;
                        live.delete("generation")?;
                        let child = create_compaction(
                            &tx,
                            &compaction,
                            conversation_id,
                            CompactionInput {
                                reason: CompactionReason::Overflow,
                                instructions: None,
                            },
                            Some(task_id),
                        )
                        .await?;
                        Ok(Some(Next::Waiting {
                            checkpoint: GenerationCheckpoint::Prepare {
                                attempt,
                                compacted: Some(child),
                                overflow: Some(text),
                                threshold: false,
                                forced,
                                note,
                                streams,
                            },
                            on: vec![child.erase()],
                            policy: JoinPolicy::AllSettled,
                        }))
                    },
                    cx,
                )
                .await;
        }
        // A noted retry is a new request, due at once (R2): nothing is
        // overloaded. A transient retry's wait is drawn once and
        // committed with the retry checkpoint, so a replay resumes at
        // the same instant: full jitter under the policy's step, never
        // before the server's Retry-After. A server wait above the cap
        // (H5) sends no retry: a retry before the server's time cannot
        // succeed, so the run fails at once with the server's time.
        Step::Retry => {
            let retries = attempt.saturating_sub(u64::from(at.notes));
            let retries = u32::try_from(retries).unwrap_or(u32::MAX);
            let wait = retry_after(&settings.retry, retries, &mut message);
            match wait {
                Some(wait) => {
                    let spent = spends_stream(&reply, stream_cut, at, &reply_limits);
                    Some((
                        runtime.now()? + wait,
                        streams.saturating_add(u32::from(spent)),
                    ))
                }
                None => None,
            }
        }
        Step::Note => Some((runtime.now()?, streams)),
        Step::Fail(Failure::Model) => {
            // A turn that dies on a stream cut past its budgets fails with
            // the cuts and their cause, not the bare transport word: the
            // model, how often its stream was cut this turn, the last
            // failure, and the setting that lets another model take the
            // turn.
            if stream_cut {
                let cuts = streams.saturating_add(1);
                let cause = message
                    .error_message
                    .as_deref()
                    .filter(|cause| !cause.is_empty())
                    .unwrap_or("unknown");
                message.error_message = Some(format!(
                    "{}'s stream was cut {cuts} times; last failure: {cause}. Set \
                     model.backups to let another model take the turn.",
                    request.model.model_id
                ));
            }
            None
        }
    };
    let commit_runtime = runtime.clone();
    runtime
        .commit(
            move |tx, _current| async move {
                let runtime = commit_runtime;
                // A failure ends the run at a final boundary; a
                // retry keeps the run and places nothing.
                let settlement = match retry {
                    Some((until, streams)) => Settlement::Retry { until, streams },
                    None => Settlement::Fail(
                        prepare_boundary(&tx, conversation_id, queue_modes(&runtime)).await?,
                    ),
                };
                let live = tx.doc(&LIVE_DOC, conversation_id).await?;
                let error = message.error_message.clone();
                let stop_reason = message.stop_reason;
                append_assistant(&tx, conversation_id, message).await?;
                let boundary = match settlement {
                    Settlement::Fail(boundary) => boundary,
                    Settlement::Retry { until, streams } => {
                        let note = retry_note(at, cause, request.note);
                        let generation = LiveGeneration {
                            retry: Some(LiveRetry {
                                at: until,
                                error: error.unwrap_or_default(),
                            }),
                            ..live_generation(attempt)
                        };
                        live.set("generation", to_json(&generation)?)?;
                        return Ok(Some(Next::Running {
                            checkpoint: GenerationCheckpoint::Retry {
                                attempt,
                                compacted,
                                until,
                                forced,
                                note,
                                streams,
                            },
                        }));
                    }
                };
                let text = error.unwrap_or_else(|| {
                    format!(
                        "Model response ended with stop reason {}",
                        stop_reason.as_str()
                    )
                });
                end_failed_run(
                    &tx,
                    &runtime,
                    &live,
                    boundary,
                    &SubmissionSettlement::Unanswered {
                        reason: "model_error".to_owned(),
                        detail: Some(to_json(&text)?),
                    },
                )
                .await?;
                failed(text, "model_error").map(Some)
            },
            cx,
        )
        .await
}

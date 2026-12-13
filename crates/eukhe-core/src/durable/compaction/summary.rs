//! `before_compact`: eukhe's own summary of a durable compaction (the old
//! engine's `compact_session::execute_compaction` over the Harness's
//! `CompactionRequest`): the old summarizer prompts and serializer
//! (`compaction_utils`), the auxiliary-model routing (`auxiliaryModel`,
//! TS #2411), the previous summary's update mode, the recent-state anchor
//! (TS #2385), and the `[compaction-summary]` wrapper.
//! The summary text deltas stream to the session's
//! [`SummaryDeltaSink`](super::HostDeps) while the summarizer answers.
//!
//! Chat-memory roots decline: their next turn starts fresh from the
//! settled view, so the context a summary would replace is dropped anyway
//! (the threshold skip).

use eukhe_ai::utils::text::MessageContent;
use std::collections::VecDeque;
use std::sync::Arc;

use eukhe_ai::models::ModelsSimpleStreamOptions;
use eukhe_ai::types::SimpleStreamOptions;
use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_ai::utils::overflow::is_context_overflow;
use eukhe_chord::context::Context;
use eukhe_durable::entries::{CompactionSummary, COMPACTION_ENTRY};
use eukhe_durable::harness::types::{
    BeforeCompactHook, CompactionDecision, CompactionRequest, HookApi,
};
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_tokens::{TokenBudgetCheck, Tokenizer};
use eukhe_types::pi_ai::{
    AssistantMessageEvent, CacheRetention, Context as PiContext, Message, StopReason,
};
use eukhe_types::session::AgentMessage;
use futures::{FutureExt, StreamExt};
use serde_json::json;

use crate::durable::observe::compaction_trace::trace;

use super::auxiliary_model::{
    resolve_auxiliary_model, show_auxiliary_notice, AuxiliaryModelContext, AuxiliaryResolution,
};
use super::head;
use super::summary_request::{
    build_summarization_request_for_text, clamp_conversation_to_budget,
    history_summary_completion_budget, min_summary_input_tokens, plan_summary_windows,
    summary_input_budget_tokens, summary_request_tokens,
};
use super::utils::{
    compute_file_lists, extract_file_ops_from_message, format_file_operations,
    serialize_conversation, FileOperations, SUMMARIZATION_SYSTEM_PROMPT,
};

use super::CompactionRuntime;

/// The `before_compact` hook of `eukhe.compaction`.
pub(super) fn before_compact_hook(runtime: &Arc<CompactionRuntime>) -> BeforeCompactHook {
    let runtime = Arc::clone(runtime);
    Arc::new(
        move |request: &CompactionRequest, api: &HookApi, cx: &Context| {
            let (runtime, request, api, cx) = (
                Arc::clone(&runtime),
                request.clone(),
                api.clone(),
                cx.clone(),
            );
            async move { decide(&runtime, &request, &api, &cx).await }.boxed()
        },
    )
}

/// One hook invocation: decline, or summarize and answer the summary.
async fn decide(
    runtime: &Arc<CompactionRuntime>,
    request: &CompactionRequest,
    api: &HookApi,
    cx: &Context,
) -> SessionResult<Option<CompactionDecision>> {
    let deps = &runtime.deps;
    trace(
        "compact.enter",
        &json!({ "customInstructions": request.instructions.is_some() }),
    );
    let harness = deps.harness.require()?;
    let Some(conversation) = harness.conversation(api.conversation_id(), cx).await? else {
        return Ok(Some(CompactionDecision::Decline));
    };
    // The compaction head (a previous summary) leads the summarized
    // entries; everything after it is this compaction's history.
    let (head_summary, history_records) = match request.entries.as_slice() {
        [head, history @ ..] if head.kind == COMPACTION_ENTRY.kind() => {
            (head::previous_summary(head)?, history)
        }
        entries => (head::PreviousSummary::default(), entries),
    };
    let previous = head_summary.summary;
    let history = head::agent_messages(head::flattened_models(history_records.iter()))
        .map_err(|error| SessionError::error(format!("{error:#}")))?;
    if history.is_empty() && previous.is_none() {
        // Nothing new and nothing to update (too short to compact):
        // the compaction ends without a summary.
        return Ok(Some(CompactionDecision::Decline));
    }
    // The recent-state anchor: the newest assistant text of the kept tail.
    let anchor = kept_tail_anchor(&conversation, request, cx).await?;
    // File operations: the previous summary's carried lists plus the
    // history's operations, merged and re-formatted (TS #2385).
    let mut file_ops = FileOperations::default();
    file_ops.read.extend(head_summary.read_files);
    file_ops.edited.extend(head_summary.modified_files);
    for message in &history {
        extract_file_ops_from_message(message, &mut file_ops);
    }
    let (read_files, modified_files) = compute_file_lists(&file_ops);

    // The model: the conversation's agent model, routed through
    // `auxiliaryModel` when that is set and usable (TS #2411). A set
    // selector that is not used shows the session why.
    let agent = conversation.agent(cx).await?;
    let Some(model) = agent.model.as_ref().and_then(|reference| {
        deps.models
            .get_model(&reference.provider, &reference.model_id)
    }) else {
        // No model resolves: the built-in summarizer path fails the same
        // way (fail_no_model), so decline and let it answer.
        return Ok(None);
    };
    let reserve = deps.settings.manager().get_compaction_reserve_tokens();
    let routed = route_auxiliary(
        deps,
        &model,
        &history,
        previous.as_deref(),
        anchor.as_deref(),
        request.instructions.as_deref(),
        reserve,
    );
    if let Some(text) = routed.notice {
        show_auxiliary_notice(&conversation, text, cx).await;
    }
    let mut model = routed.model;
    // The completion budget (TS `generateSummary`: floor(0.8 * reserve)),
    // clamped by the model's own limit like the harness's pin.
    let mut max_tokens = history_summary_completion_budget(reserve);
    if model.max_tokens > 0 {
        max_tokens = max_tokens.min(model.max_tokens);
    }
    model.max_tokens = max_tokens;

    let mut options: ModelsSimpleStreamOptions = SimpleStreamOptions {
        stream: eukhe_ai::types::StreamOptions {
            max_tokens: Some(max_tokens),
            cache_retention: Some(CacheRetention::None),
            ..eukhe_ai::types::StreamOptions::default()
        },
        ..SimpleStreamOptions::default()
    }
    .into();
    options.options.stream.request.api_key = routed.api_key;
    options.options.stream.request.headers = routed.headers.map(|headers| {
        headers
            .into_iter()
            .map(|(name, value)| (name, Some(value)))
            .collect()
    });
    // `abort_compaction` (a task abort) cancels the in-flight summarizer,
    // like pi-durable's own summarize phase.
    let signal = cx.abort_signal();
    options.options.stream.request.signal.clone_from(&signal);

    // The summary windows, counted with the summarizer's tokenizer: the
    // whole conversation in one call when it fits the summarizer's input
    // budget, else windows that each fit it, each folding into the summary
    // carried out of the one before. A window that is one message above the
    // budget (an oversized paste) is clamped to it. A summarizer that still
    // overflows (its provider accepts less than the catalog window) halves
    // what was sent and plans that window again, until the budget falls
    // below the floor.
    let tokenizer = model_tokenizer(&model);
    // The head supplies model messages only (user, assistant, tool result),
    // so the history is already in the form convert_to_llm would return.
    let budget = summary_input_budget_tokens(model.context_window, max_tokens);
    let floor = min_summary_input_tokens(model.context_window);
    let whole = serialize_conversation(&history);
    let fit = tokenizer.check_token_budget(&[&whole], budget);
    let mut pending: VecDeque<SummaryWindow> = if fit.fits {
        VecDeque::from([SummaryWindow {
            messages: history,
            budget,
            checked: Some((whole, fit)),
        }])
    } else {
        drop(whole);
        SummaryWindow::plan(history, &tokenizer, budget).collect()
    };
    let mut carried = previous;
    while let Some(window) = pending.pop_front() {
        // A budget probe, not a raw count: a window whose bytes already fit
        // needs neither the exact count nor the clamp; one past the budget
        // hands back the exact count the proportional clamp divides by.
        let (text, fit) = window.checked.unwrap_or_else(|| {
            let text = serialize_conversation(&window.messages);
            let fit = tokenizer.check_token_budget(&[&text], window.budget);
            (text, fit)
        });
        let sent = clamp_conversation_to_budget(text, window.budget, fit.tokens);
        let request_messages = build_summarization_request_for_text(
            &sent,
            request.instructions.as_deref(),
            carried.as_deref(),
            anchor.as_deref(),
        );
        drop(sent);
        let mut messages: Vec<Message> = Vec::with_capacity(request_messages.len());
        for message in &request_messages {
            let value = serde_json::to_value(message)
                .map_err(|error| SessionError::error(error.to_string()))?;
            messages.push(
                serde_json::from_value(value)
                    .map_err(|error| SessionError::error(error.to_string()))?,
            );
        }
        let context = PiContext {
            system_prompt: Some(SUMMARIZATION_SYSTEM_PROMPT.to_owned()),
            messages,
            tools: None,
        };
        trace(
            "compact.summarizer_request",
            &json!({ "maxTokens": max_tokens }),
        );
        // Stream the summarizer, forwarding every text delta to the live
        // summary sink. Only the last window's text is the summary a
        // client accumulating deltas must hold.
        let forward_sink = deps
            .summary_delta
            .as_ref()
            .filter(|_| pending.is_empty())
            .cloned();
        let stream = deps.models.stream_simple(&model, context, options.clone());
        let events = stream.events();
        let drain = tokio::spawn(async move {
            let mut events = events;
            while let Some(event) = events.next().await {
                if let (Some(sink), AssistantMessageEvent::TextDelta { delta, .. }) =
                    (&forward_sink, &event)
                {
                    sink(delta);
                }
            }
        });
        let reply = stream.result().await;
        let _ = drain.await;
        if let Some(signal) = &signal {
            signal.throw_if_aborted().map_err(SessionError::Aborted)?;
        }
        // The failure label ("Summarization failed"): an error
        // stop bubbles out of the hook and fails the compaction task.
        if reply.stop_reason == StopReason::Error {
            // Halve what was sent, not the budget it was planned against:
            // the window the cheap fit path never counted pays for its
            // exact size here.
            let sent_tokens = if fit.exact {
                fit.tokens
            } else {
                tokenizer.count_text(&serialize_conversation(&window.messages))
            };
            let halved = window.budget.min(sent_tokens) / 2;
            if !is_context_overflow(&reply, Some(model.context_window)) || halved < floor {
                let message = reply.error_message.unwrap_or_default();
                return Err(SessionError::error(format!(
                    "Summarization failed: {message}"
                )));
            }
            for window in SummaryWindow::plan(window.messages, &tokenizer, halved).rev() {
                pending.push_front(window);
            }
            continue;
        }
        carried = Some(reply.content.content_text("\n").into_owned());
    }
    let summary_text = carried.unwrap_or_default();
    // The parts the live stream never carried (the file-operations block
    // never flows through the summarizer) flush through the sink so a
    // client accumulating deltas holds the committed text.
    if let Some(sink) = &deps.summary_delta {
        let file_block = format_file_operations(&read_files, &modified_files);
        if !file_block.is_empty() {
            sink(&file_block);
        }
    }
    let summary = CompactionSummary {
        summary: summary_text,
        read_files,
        modified_files,
    };
    Ok(Some(CompactionDecision::Rendered {
        text: head::rendered_summary(&summary),
        summary,
    }))
}

/// One planned summarization call: its messages,
/// already converted for the model, the budget they were packed for, and
/// their serialization when the fit check already made it.
struct SummaryWindow {
    messages: Vec<AgentMessage>,
    budget: u64,
    checked: Option<(String, TokenBudgetCheck)>,
}

impl SummaryWindow {
    /// The windows of `messages` under `budget` ([`plan_summary_windows`]).
    fn plan(
        messages: Vec<AgentMessage>,
        tokenizer: &Tokenizer,
        budget: u64,
    ) -> impl DoubleEndedIterator<Item = Self> {
        plan_summary_windows(messages, tokenizer, budget)
            .into_iter()
            .map(move |messages| Self {
                messages,
                budget,
                checked: None,
            })
    }
}

/// The recent-state anchor over the kept tail: the newest assistant text
/// of the entries from `first_kept` on (the committed context, so a busy
/// conversation reads its placed state).
async fn kept_tail_anchor(
    conversation: &Conversation,
    request: &CompactionRequest,
    cx: &Context,
) -> SessionResult<Option<String>> {
    let view = conversation
        .context(cx, eukhe_durable::harness::types::ContextOptions::default())
        .await?;
    let start = view
        .entries
        .iter()
        .position(|entry| entry.id == request.first_kept)
        .unwrap_or(view.entries.len());
    let kept = view.entries[start..].iter().map(AsRef::as_ref);
    Ok(head::recent_state_anchor(head::flattened_models(kept)))
}

/// Route the summarizer through `auxiliaryModel` when it is set, usable,
/// and its known window fits the exact request this compaction issues,
/// counted with that model's tokenizer (TS #2411 `_resolveAuxiliaryModel`);
/// otherwise the session model with no key of its own (the session's
/// [`Models`] already carry its auth).
fn route_auxiliary(
    deps: &super::HostDeps,
    session_model: &eukhe_types::pi_ai::Model,
    history: &[eukhe_types::session::AgentMessage],
    previous: Option<&str>,
    anchor: Option<&str>,
    custom_instructions: Option<&str>,
    reserve: u64,
) -> AuxiliaryResolution {
    let context = AuxiliaryModelContext {
        cwd: deps.cwd.clone(),
        agent_dir: deps.agent_dir.clone(),
    };
    resolve_auxiliary_model(
        &context,
        &deps.models,
        &deps.auxiliary_notices,
        "compaction summary",
        session_model,
        |model| {
            Some(summary_request_tokens(
                &model_tokenizer(model),
                history,
                &[],
                false,
                previous,
                anchor,
                custom_instructions,
                reserve,
            ))
        },
    )
}

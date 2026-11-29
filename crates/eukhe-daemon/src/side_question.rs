//! The worker's live side-question runs.
//!
//! Port of the TS daemon-mode side-question surface: the run registry
//! (`sideQuestionRuns`), the `start_side_question`/`abort_side_question`
//! handlers with their exact error strings, and the `side_question_event`
//! frames the worker pushes to the supervisor. The answer is one ephemeral
//! model request over the main conversation's context (its model, thinking
//! level, system prompt, and tool declarations, so the provider-side cache
//! prefix holds); nothing of the run enters the session.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_ai::models::ModelsSimpleStreamOptions;
use eukhe_ai::types::SimpleStreamOptions;
use eukhe_ai::utils::retry::{is_retryable_assistant_error, retry_wait, RetryDelay, RetryWait};
use eukhe_chord::context::{AbortController, AbortSignal, Context, BACKGROUND_CONTEXT};
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, AssistantMessageEvent, Message, ModelThinkingLevel,
    StopReason, TextContent, ThinkingLevel, Tool, ToolCall, ToolResultMessage, UserContent,
    UserContentBlock, UserMessage,
};
use futures::StreamExt;
use serde_json::{json, Map, Value};

use crate::protocol::{response_failure, response_success, DaemonOutbound, DaemonResponse};
use crate::worker::{EventPump, HostedSession, OutboundFrame, SessionSlot};

const SIDE_QUESTION_INSTRUCTION: &str = "The user asked this via `/btw` — a temporary side thread cloned from the main conversation to answer a question without interrupting the main work. Tools (including `python`) are deactivated in this side thread and return an error if called; answer using only the conversation context above. The user may send follow-up side questions. Nothing here is added to the main session, so don't start or plan main-session work from this thread.";

/// The deactivated-tool answer a side-thread tool call reads.
const SIDE_QUESTION_TOOL_BLOCKED: &str =
    "Tools are deactivated in this side thread. Answer from the conversation context.";

/// Backstop for a model that keeps calling deactivated tools instead of answering.
const SIDE_QUESTION_MAX_TURNS: u32 = 3;

/// Prompt sent to the side run: the question wrapped in a side-question tag,
/// with the side-thread instruction prepended on the first turn.
fn side_question_prompt(question: &str, is_first_turn: bool) -> String {
    let body = if is_first_turn {
        format!("{SIDE_QUESTION_INSTRUCTION}\n\n{question}")
    } else {
        question.to_string()
    };
    format!("<side_question>\n{body}\n</side_question>")
}

/// One completed side-question exchange, replayed into a follow-up run.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SideQuestionTurn {
    pub question: String,
    pub answer: String,
}

/// One side-question request (the `start_side_question` command fields).
#[derive(Debug, Clone)]
struct SideQuestionRequest {
    /// Caller-generated id; echoed on every event of the run.
    side_question_id: String,
    question: String,
    /// Earlier `{question, answer}` exchanges replayed before the question.
    previous_turns: Vec<SideQuestionTurn>,
}

/// How one side-question run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SideQuestionOutcome {
    /// Answered; the string is the final answer text.
    Complete { answer: String },
    /// Aborted mid-run; the string is the partial answer streamed so far.
    Aborted { answer: String },
    /// Failed; the string is the provider/engine error message.
    Failed { answer: String, error: String },
}

/// Wire form of one side-question status (TS `SideQuestionStatus`).
const SIDE_QUESTION_STATUS_RUNNING: &str = "running";
const SIDE_QUESTION_STATUS_COMPLETE: &str = "complete";
const SIDE_QUESTION_STATUS_CANCELLED: &str = "cancelled";
const SIDE_QUESTION_STATUS_ERROR: &str = "error";

/// Wire form of one side-question event (TS `SideQuestionEvent`).
fn side_question_event_value(
    request: &SideQuestionRequest,
    answer: &str,
    status: &str,
    error_message: Option<&str>,
) -> Value {
    let mut event = json!({
        "id": request.side_question_id,
        "question": request.question,
        "answer": answer,
        "status": status,
    });
    if let Some(error_message) = error_message {
        event["errorMessage"] = json!(error_message);
    }
    event
}

impl SideQuestionOutcome {
    /// The TS wire status of this outcome.
    fn status_str(&self) -> &'static str {
        match self {
            SideQuestionOutcome::Complete { .. } => SIDE_QUESTION_STATUS_COMPLETE,
            SideQuestionOutcome::Aborted { .. } => SIDE_QUESTION_STATUS_CANCELLED,
            SideQuestionOutcome::Failed { .. } => SIDE_QUESTION_STATUS_ERROR,
        }
    }

    /// The answer text carried by the final event (partial on abort/failure).
    fn answer(&self) -> &str {
        match self {
            SideQuestionOutcome::Complete { answer }
            | SideQuestionOutcome::Aborted { answer }
            | SideQuestionOutcome::Failed { answer, .. } => answer,
        }
    }

    /// The error message carried by the final event, when the run failed.
    fn error_message(&self) -> Option<&str> {
        match self {
            SideQuestionOutcome::Failed { error, .. } => Some(error.as_str()),
            SideQuestionOutcome::Complete { .. } | SideQuestionOutcome::Aborted { .. } => None,
        }
    }
}

fn cx() -> &'static Context {
    &BACKGROUND_CONTEXT
}

/// A live run (TS `sideQuestionRuns` entries): which client owns it and how
/// to abort it.
struct SideQuestionRun {
    client_id: String,
    abort: AbortController,
}

/// The worker's side-question machinery: registry plus the command handlers.
pub(crate) struct SideQuestionManager {
    session: SessionSlot,
    events: Arc<EventPump>,
    active_session_id: String,
    runs: Arc<Mutex<HashMap<String, SideQuestionRun>>>,
    /// Set (under the registry lock) once a close path (`shutdown`, `kill`)
    /// begins aborting: the close must own the registry's tail — no run may
    /// be admitted after the aborts, or its pane would wedge on a turn no
    /// terminal event will ever settle when the worker exits.
    closing: AtomicBool,
}

impl SideQuestionManager {
    pub(crate) fn new(
        session: SessionSlot,
        events: Arc<EventPump>,
        active_session_id: String,
    ) -> Self {
        SideQuestionManager {
            session,
            events,
            active_session_id,
            runs: Arc::new(Mutex::new(HashMap::new())),
            closing: AtomicBool::new(false),
        }
    }

    /// `start_side_question` (TS handler): one run per client per session;
    /// the response acknowledges before the run answers, results stream as
    /// `side_question_event` frames.
    pub(crate) fn start(&self, payload: &Value) -> DaemonResponse {
        let side_question_id = payload
            .get("sideQuestionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if side_question_id.is_empty() {
            return response_failure(
                None,
                "start_side_question",
                "Side question id is required",
                None,
            );
        }
        let question = payload
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if question.is_empty() {
            return response_failure(
                None,
                "start_side_question",
                "Question cannot be empty",
                None,
            );
        }
        let Some(hosted) = self.session.get() else {
            return response_failure(
                None,
                "start_side_question",
                "Session is still initializing",
                None,
            );
        };
        let client_id = payload
            .get("clientId")
            .and_then(Value::as_str)
            .unwrap_or("anonymous")
            .to_string();
        let previous_turns: Vec<SideQuestionTurn> = payload
            .get("previousTurns")
            .and_then(Value::as_array)
            .map(|turns| {
                turns
                    .iter()
                    .filter_map(|turn| serde_json::from_value(turn.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();

        let controller = AbortController::new();
        {
            let mut runs = self.runs.lock().unwrap();
            // The admission check rides the registry lock: `abort_all` sets
            // `closing` under the same lock before it aborts, so a start is
            // either admitted before the close's aborts (and aborted with
            // the rest) or rejected once the close owns the registry.
            if self.closing.load(Ordering::SeqCst) {
                return response_failure(
                    None,
                    "start_side_question",
                    &format!("Active session {} is closing", self.active_session_id),
                    None,
                );
            }
            if runs.contains_key(&side_question_id) {
                return response_failure(
                    None,
                    "start_side_question",
                    &format!("Side question already exists: {side_question_id}"),
                    None,
                );
            }
            if runs.values().any(|run| run.client_id == client_id) {
                return response_failure(
                    None,
                    "start_side_question",
                    "A side question is already running for this client and session",
                    None,
                );
            }
            runs.insert(
                side_question_id.clone(),
                SideQuestionRun {
                    client_id,
                    abort: controller.clone(),
                },
            );
        }
        self.spawn_run(
            hosted,
            SideQuestionRequest {
                side_question_id,
                question,
                previous_turns,
            },
            controller.signal(),
        );
        response_success(None, "start_side_question", None)
    }

    /// `abort_side_question` (TS handler): only the owner client can abort.
    pub(crate) fn abort(&self, payload: &Value) -> DaemonResponse {
        let side_question_id = payload
            .get("sideQuestionId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let client_id = payload
            .get("clientId")
            .and_then(Value::as_str)
            .unwrap_or("anonymous");
        let runs = self.runs.lock().unwrap();
        let aborted = match runs.get(side_question_id) {
            Some(run) if run.client_id == client_id => {
                run.abort.abort(None);
                true
            }
            _ => false,
        };
        response_success(
            None,
            "abort_side_question",
            Some(json!({ "aborted": aborted })),
        )
    }

    /// Abort every run owned by `client_id` (TS `abortSideQuestionsFor`),
    /// the detach path. The entries STAY registered: each run drops its
    /// own entry and queues its terminal cancelled event under one registry
    /// hold, so the registry only drains after the frames queued — a
    /// detach racing a close cannot empty the registry underneath the
    /// close's settle and let the worker exit before the cancelled events
    /// reached the pump.
    pub(crate) fn abort_for_client(&self, client_id: &str) {
        let runs = self.runs.lock().unwrap();
        for run in runs.values() {
            if run.client_id == client_id {
                run.abort.abort(None);
            }
        }
    }

    /// Abort every live run (session close) and close the admission gate.
    /// The run tasks observe the abort and settle through the terminal
    /// path, which frees the registry entry and queues the cancelled event
    /// under one registry hold, so the drained registry means every
    /// cancelled event was queued.
    pub(crate) fn abort_all(&self) {
        let runs = self.runs.lock().unwrap();
        self.closing.store(true, Ordering::SeqCst);
        for run in runs.values() {
            run.abort.abort(None);
        }
    }

    /// Abort every live run and wait (bounded) for their terminal events to
    /// queue on the event pump. The close paths (`shutdown`, `kill`) must
    /// deliver the cancelled events before the process exits (TS
    /// `closeSession` aborts the session's side questions per attached
    /// client before the client sockets end).
    pub(crate) async fn abort_all_and_settle(&self, settle_timeout: Duration) {
        self.abort_all();
        let deadline = tokio::time::Instant::now() + settle_timeout;
        loop {
            let drained = self.runs.lock().unwrap().is_empty();
            if drained || tokio::time::Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Spawn the run task: it emits the event frames and owns the registry
    /// lifetime.
    fn spawn_run(
        &self,
        hosted: Arc<HostedSession>,
        request: SideQuestionRequest,
        signal: AbortSignal,
    ) {
        let runs = Arc::clone(&self.runs);
        let events = Arc::clone(&self.events);
        let active_session_id = self.active_session_id.clone();
        tokio::spawn(async move {
            // The run opens with a running event before the model streams
            // anything (TS emits `running` at the start of the done chain).
            let emit_running = |answer: &str| {
                emit_side_question_frame(
                    &events,
                    &active_session_id,
                    side_question_event_value(&request, answer, SIDE_QUESTION_STATUS_RUNNING, None),
                );
            };
            emit_running("");
            let outcome = run_side_question(&hosted, &request, &signal, &emit_running).await;
            let event = side_question_event_value(
                &request,
                outcome.answer(),
                outcome.status_str(),
                outcome.error_message(),
            );
            // The registry entry drops BEFORE the terminal frame queues, and
            // both run under ONE registry hold: a same-id restart that reacts
            // to the cancelled event can only take the lock after this hold
            // released, so it reads a registry where the id is already free.
            // The shared hold keeps the close paths' settle contract: the
            // drained registry means every terminal event was queued.
            let mut runs = runs.lock().unwrap();
            runs.remove(&request.side_question_id);
            emit_side_question_frame(&events, &active_session_id, event);
        });
    }
}

/// pi-ai `reasoning` of a thinking level; `off` sends none.
fn reasoning(level: ModelThinkingLevel) -> Option<ThinkingLevel> {
    match level {
        ModelThinkingLevel::Off => None,
        ModelThinkingLevel::Minimal => Some(ThinkingLevel::Minimal),
        ModelThinkingLevel::Low => Some(ThinkingLevel::Low),
        ModelThinkingLevel::Medium => Some(ThinkingLevel::Medium),
        ModelThinkingLevel::High => Some(ThinkingLevel::High),
        ModelThinkingLevel::Xhigh => Some(ThinkingLevel::Xhigh),
        ModelThinkingLevel::Max => Some(ThinkingLevel::Max),
    }
}

/// The text blocks of an assistant message, joined.
fn assistant_text(message: &AssistantMessage) -> String {
    message
        .content
        .iter()
        .filter_map(|block| match block {
            AssistantContentBlock::Text(text) => Some(text.text.as_ref()),
            AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => None,
        })
        .collect()
}

fn user_message(text: String) -> Message {
    Message::User(UserMessage {
        content: UserContent::Text(text),
        timestamp: 0,
    })
}

/// Answer one side question: the main conversation's model context, the
/// earlier side turns, then the question, as ephemeral requests. The
/// tool declarations ride along (the provider-side cache prefix holds),
/// but every call answers the block error and the follow-up turn answers
/// from context — with a turn cap
/// backstopping a model that keeps calling, and provider failures retry
/// with the session's retry policy. Each streamed text update reaches
/// `on_update`; `signal` aborts the run.
async fn run_side_question(
    hosted: &HostedSession,
    request: &SideQuestionRequest,
    signal: &AbortSignal,
    on_update: &(dyn Fn(&str) + Send + Sync),
) -> SideQuestionOutcome {
    let failed = |error: String| SideQuestionOutcome::Failed {
        answer: String::new(),
        error,
    };
    let main = match hosted.main() {
        Ok(main) => main,
        Err(error) => return failed(error.to_string()),
    };
    let (agent, view) = match futures::try_join!(
        main.agent(cx()),
        main.context(
            cx(),
            eukhe_durable::harness::types::ContextOptions::default()
        )
    ) {
        Ok(read) => read,
        Err(error) => return failed(error.to_string()),
    };
    let Some(model) = agent.model.as_ref().and_then(|model| {
        hosted
            .deps()
            .models
            .get_model(&model.provider, &model.model_id)
    }) else {
        return failed("Select a model before asking a side question".to_string());
    };
    // The tools the main context offers, declared the same so the cache
    // prefix holds; the side loop never executes one.
    let tools: Vec<Tool> = agent.tools.iter().map(|tool| tool.tool()).collect();
    let retry = eukhe_durable::harness::agent::resolve_settings(Some(
        &eukhe_core::durable::harness_settings(&hosted.deps().settings.manager()),
    ))
    .retry;
    // The main context first (system prompt and tool declarations ride its
    // system messages), then the replayed side turns, then the question.
    let mut messages: Vec<Message> = view
        .messages
        .iter()
        .map(|message| Message::clone(message))
        .collect();
    for (index, turn) in request.previous_turns.iter().enumerate() {
        messages.push(user_message(side_question_prompt(
            &turn.question,
            index == 0,
        )));
        let mut answer: AssistantMessage = match serde_json::from_value(json!({
            "role": "assistant",
            "content": [{ "type": "text", "text": turn.answer }],
            "api": model.api,
            "provider": model.provider,
            "model": model.id,
            "usage": {
                "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
                "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
            },
            "stopReason": "stop",
            "timestamp": 0,
        })) {
            Ok(answer) => answer,
            Err(error) => return failed(error.to_string()),
        };
        answer.thinking_level = None;
        messages.push(Message::Assistant(answer));
    }
    messages.push(user_message(side_question_prompt(
        &request.question,
        request.previous_turns.is_empty(),
    )));

    let mut answer = String::new();
    // The text of every assistant turn this run appended (a turn-capped
    // run ends on tool results; its answer is the last non-empty text).
    let mut turn_texts: Vec<String> = Vec::new();
    let mut tool_turns = 0u32;
    let mut retries = 0u64;
    loop {
        let mut options = SimpleStreamOptions {
            reasoning: reasoning(agent.thinking_level),
            disable_reasoning: matches!(agent.thinking_level, ModelThinkingLevel::Off),
            ..SimpleStreamOptions::default()
        };
        options.stream.request.signal = Some(signal.clone());
        let context = eukhe_types::pi_ai::Context {
            system_prompt: None,
            messages: messages.clone(),
            tools: (!tools.is_empty()).then(|| tools.clone()),
        };
        let stream = hosted.deps().models.stream_simple(
            &model,
            context,
            ModelsSimpleStreamOptions::from(options),
        );
        let mut events = stream.events();
        while let Some(event) = events.next().await {
            let (AssistantMessageEvent::TextDelta { partial, .. }
            | AssistantMessageEvent::TextEnd { partial, .. }) = &event
            else {
                continue;
            };
            let text = partial.read(assistant_text);
            if text != answer {
                answer = text;
                on_update(&answer);
            }
        }
        let message = stream.result().await;
        if signal.aborted() || message.stop_reason == StopReason::Aborted {
            return SideQuestionOutcome::Aborted { answer };
        }
        let text = assistant_text(&message);
        let calls: Vec<ToolCall> = message
            .content
            .iter()
            .filter_map(|block| match block {
                AssistantContentBlock::ToolCall(call) => Some(call.clone()),
                AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_) => None,
            })
            .collect();
        messages.push(Message::Assistant(message.clone()));
        turn_texts.push(text);
        if !calls.is_empty() && message.stop_reason != StopReason::Error {
            // Tools are deactivated in this side thread: each call
            // answers the block error, and the next turn answers from
            // context; the cap backstops a model that keeps calling.
            tool_turns += 1;
            if tool_turns >= SIDE_QUESTION_MAX_TURNS {
                return capped_answer(turn_texts, answer);
            }
            for call in calls {
                messages.push(Message::ToolResult(blocked_result(&call)));
            }
            continue;
        }
        match message.stop_reason {
            StopReason::Error
                if retry.enabled
                    && retries < u64::from(retry.max_retries)
                    && is_retryable_assistant_error(&message) =>
            {
                // Drop the failed assistant turn and re-run (the old
                // engine's recovery), after the policy's backoff, never
                // before the server's wait; a server wait above the cap
                // fails at once with the server's time. A cancel that
                // raced the failure aborts the run.
                let wait = retry_wait(
                    RetryDelay {
                        base_delay_ms: retry.base_delay_ms,
                        max_agent_delay_ms: retry.max_agent_delay_ms,
                    },
                    u32::try_from(retries + 1).unwrap_or(u32::MAX),
                    &message,
                );
                let delay = match wait {
                    RetryWait::After(delay) => delay,
                    RetryWait::Refused { server_ms, cap_ms } => {
                        let error = message.error_message.as_deref().unwrap_or_default();
                        return SideQuestionOutcome::Failed {
                            answer,
                            error: RetryWait::refusal(server_ms, cap_ms, error),
                        };
                    }
                };
                messages.pop();
                turn_texts.pop();
                let cancelled = signal.cancellation_token();
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_millis(delay as u64)) => {}
                    () = cancelled.cancelled() => return SideQuestionOutcome::Aborted { answer },
                }
                retries += 1;
            }
            StopReason::Error => {
                return SideQuestionOutcome::Failed {
                    answer,
                    error: message
                        .error_message
                        .unwrap_or_else(|| "Side question failed".to_string()),
                };
            }
            _ if answer.is_empty() => {
                return SideQuestionOutcome::Failed {
                    answer,
                    error: "The side question ended without an answer".to_string(),
                };
            }
            _ => return SideQuestionOutcome::Complete { answer },
        }
    }
}

/// The answer of a turn-capped run (it ended on tool results): the last
/// non-empty text its turns produced, else the streamed partial.
fn capped_answer(turn_texts: Vec<String>, streamed: String) -> SideQuestionOutcome {
    let answer = turn_texts
        .into_iter()
        .rev()
        .find(|text| !text.is_empty())
        .unwrap_or(streamed);
    if answer.is_empty() {
        SideQuestionOutcome::Failed {
            answer: String::new(),
            error: "The side question ended without an answer".to_string(),
        }
    } else {
        SideQuestionOutcome::Complete { answer }
    }
}

/// The deactivated-tool answer one side-thread call reads: the block
/// error.
fn blocked_result(call: &ToolCall) -> ToolResultMessage {
    ToolResultMessage {
        tool_call_id: call.id.clone(),
        tool_name: call.name.clone(),
        content: vec![UserContentBlock::Text(TextContent::new(
            SIDE_QUESTION_TOOL_BLOCKED.to_string(),
        ))],
        details: None,
        usage: None,
        nested_calls: None,
        is_error: true,
        timestamp: 0,
        duration_ms: None,
    }
}

/// Broadcast one `side_question_event` frame for the worker's session.
fn emit_side_question_frame(events: &Arc<EventPump>, active_session_id: &str, event: Value) {
    let outbound = DaemonOutbound::SideQuestionEvent {
        active_session_id: active_session_id.to_string(),
        event,
        rest: Map::default(),
    };
    let payload = serde_json::to_vec(&outbound).unwrap_or_default();
    events.send(OutboundFrame::side_question_event(payload));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::durable_test_support::{answer, ask, hosted, kinds, Fixture};
    use eukhe_ai::providers::faux::{
        faux_assistant_message, faux_text, faux_tool_call, FauxAssistantMessageOptions,
        FauxResponseStep,
    };
    use tokio::sync::broadcast::Receiver;

    /// A reply that parks until the request's abort lands, then (once
    /// `gate` opens, when given) answers; the faux stream then ends
    /// aborted. The returned notify fires once the request reached the
    /// model, so a test aborts a run that is in flight, never one still
    /// starting. The settle happens by synchronization, never by a timing
    /// budget.
    fn parking_reply(
        gate: Option<Arc<tokio::sync::Notify>>,
    ) -> (FauxResponseStep, Arc<tokio::sync::Notify>) {
        let started = Arc::new(tokio::sync::Notify::new());
        let reached = Arc::clone(&started);
        let step = FauxResponseStep::Factory(Arc::new(move |_context, options, _state, _model| {
            reached.notify_one();
            let signal = options.and_then(|options| options.stream.request.signal.clone());
            let gate = gate.clone();
            Box::pin(async move {
                if let Some(signal) = signal {
                    signal.cancelled().await;
                }
                if let Some(gate) = gate {
                    gate.notified().await;
                }
                Ok(faux_assistant_message(
                    "partial",
                    FauxAssistantMessageOptions::default(),
                ))
            })
        }));
        (step, started)
    }

    /// Start `id` for `client` on a parked reply and wait until it is in
    /// flight.
    async fn start_parked(
        harness: &Harness,
        id: &str,
        client: &str,
        gate: Option<Arc<tokio::sync::Notify>>,
    ) {
        let (reply, started) = parking_reply(gate);
        harness.fixture.faux.append_responses(vec![reply]);
        let response = harness.manager.start(&start_payload(id, client));
        assert!(response.success, "{response:?}");
        started.notified().await;
    }

    struct Harness {
        fixture: Fixture,
        slot: SessionSlot,
        pump: Arc<EventPump>,
        manager: SideQuestionManager,
    }

    impl Harness {
        async fn new() -> Self {
            let fixture = Fixture::new();
            let slot = SessionSlot::default();
            slot.replace(hosted(&fixture).await);
            let pump = Arc::new(EventPump::new());
            let manager =
                SideQuestionManager::new(slot.clone(), Arc::clone(&pump), "sess-1".to_string());
            Harness {
                fixture,
                slot,
                pump,
                manager,
            }
        }

        async fn close(self) {
            if let Some(session) = self.slot.take() {
                session.close(cx()).await.expect("close");
            }
        }
    }

    fn start_payload(id: &str, client: &str) -> Value {
        json!({ "sideQuestionId": id, "clientId": client, "question": "what?" })
    }

    fn drain(receiver: &mut Receiver<Arc<OutboundFrame>>) -> Vec<Value> {
        let mut events = Vec::new();
        while let Ok(frame) = receiver.try_recv() {
            assert_eq!(
                frame.outbound_type,
                crate::worker::OutboundType::SideQuestionEvent
            );
            let payload: Value = serde_json::from_slice(&frame.payload).unwrap();
            events.push(payload["event"].clone());
        }
        events
    }

    fn statuses(events: &[Value]) -> Vec<String> {
        events
            .iter()
            .map(|event| event["status"].as_str().expect("status").to_string())
            .collect()
    }

    /// Wait for the terminal frame of `id` (the registry drained).
    async fn settled(manager: &SideQuestionManager) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !manager.runs.lock().unwrap().is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "the run never settled out of the registry"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// A side question answers from the main conversation's context with
    /// running frames then the complete answer, and leaves the session's
    /// history untouched.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_side_question_answers_without_touching_the_session() {
        let harness = Harness::new().await;
        let main = harness.slot.get().unwrap().main().unwrap();
        ask(&harness.fixture, &main, "hello", "hi").await;
        let before = kinds(&main).await;
        let mut receiver = harness.pump.subscribe();
        harness
            .fixture
            .faux
            .append_responses(vec![answer("forty-two")]);

        let response = harness.manager.start(&start_payload("sq-1", "client-1"));
        assert!(response.success, "{response:?}");
        settled(&harness.manager).await;

        let events = drain(&mut receiver);
        let statuses = statuses(&events);
        assert_eq!(statuses.first().map(String::as_str), Some("running"));
        assert_eq!(statuses.last().map(String::as_str), Some("complete"));
        assert_eq!(
            events.last().unwrap(),
            &json!({ "id": "sq-1", "question": "what?", "answer": "forty-two", "status": "complete" })
        );
        assert_eq!(kinds(&main).await, before, "nothing entered the session");
        harness.close().await;
    }

    /// The handler guards answer the TS error strings.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn start_guards_answer_the_ts_errors() {
        let detached = SideQuestionManager::new(
            SessionSlot::default(),
            Arc::new(EventPump::new()),
            "s".into(),
        );
        let missing = detached.start(&json!({ "question": "q" }));
        assert_eq!(
            missing.error.as_deref(),
            Some("Side question id is required")
        );
        let empty = detached.start(&json!({ "sideQuestionId": "a" }));
        assert_eq!(empty.error.as_deref(), Some("Question cannot be empty"));

        let harness = Harness::new().await;
        start_parked(&harness, "sq-1", "client-1", None).await;
        let duplicate = harness.manager.start(&start_payload("sq-1", "client-2"));
        assert_eq!(
            duplicate.error.as_deref(),
            Some("Side question already exists: sq-1")
        );
        let same_client = harness.manager.start(&start_payload("sq-2", "client-1"));
        assert_eq!(
            same_client.error.as_deref(),
            Some("A side question is already running for this client and session")
        );
        let foreign = harness
            .manager
            .abort(&json!({ "sideQuestionId": "sq-1", "clientId": "client-2" }));
        assert_eq!(foreign.data, Some(json!({ "aborted": false })));
        let owner = harness
            .manager
            .abort(&json!({ "sideQuestionId": "sq-1", "clientId": "client-1" }));
        assert_eq!(owner.data, Some(json!({ "aborted": true })));
        settled(&harness.manager).await;
        harness.close().await;
    }

    /// The close paths (`shutdown`, `kill`) abort every live run and wait
    /// for the cancelled events to queue before the process exits.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn shutdown_settle_queues_the_cancelled_events() {
        let harness = Harness::new().await;
        let mut receiver = harness.pump.subscribe();
        start_parked(&harness, "sq-1", "client-1", None).await;

        harness
            .manager
            .abort_all_and_settle(Duration::from_secs(5))
            .await;

        assert_eq!(
            statuses(&drain(&mut receiver)),
            ["running", "cancelled"],
            "the initial running event and the terminal cancelled event both queued"
        );
        assert!(harness.manager.runs.lock().unwrap().is_empty());
        harness.close().await;
    }

    /// A close owns the registry's tail: once the aborts began, a racing
    /// start is rejected instead of being admitted into a worker about to
    /// exit.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn start_during_the_close_is_rejected() {
        let harness = Harness::new().await;
        start_parked(&harness, "sq-1", "client-1", None).await;
        harness
            .manager
            .abort_all_and_settle(Duration::from_secs(5))
            .await;

        let late = harness.manager.start(&start_payload("sq-2", "client-1"));
        assert_eq!(
            late.error.as_deref(),
            Some("Active session sess-1 is closing")
        );
        harness.close().await;
    }

    /// The detach abort keeps the registry entry until the run's terminal
    /// cancelled event queued.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn detach_abort_settles_the_entry_it_aborts() {
        let harness = Harness::new().await;
        let mut receiver = harness.pump.subscribe();
        start_parked(&harness, "sq-1", "client-1", None).await;

        harness.manager.abort_for_client("client-1");
        settled(&harness.manager).await;

        assert_eq!(statuses(&drain(&mut receiver)), ["running", "cancelled"]);
        harness.close().await;
    }

    /// A same-id restart that reacts to the cancelled event never reads a
    /// stale registry entry: the terminal path frees the id and queues the
    /// cancelled frame under one registry hold. The probe takes the hold,
    /// opens the reply gate under it, and no cancelled frame may queue
    /// while it is taken.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn same_id_restart_after_the_cancelled_event_is_admitted() {
        let harness = Harness::new().await;
        let gate = Arc::new(tokio::sync::Notify::new());
        let mut receiver = harness.pump.subscribe();
        start_parked(&harness, "sq-1", "client-1", Some(Arc::clone(&gate))).await;
        harness.manager.abort_for_client("client-1");

        {
            let runs = harness.manager.runs.lock().unwrap();
            assert!(
                runs.contains_key("sq-1"),
                "the aborted run is still registered"
            );
            gate.notify_one();
            let deadline = std::time::Instant::now() + Duration::from_millis(300);
            while std::time::Instant::now() < deadline {
                assert!(
                    !statuses(&drain(&mut receiver))
                        .iter()
                        .any(|status| status == "cancelled"),
                    "the cancelled frame queued while the registry hold was taken"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            drop(runs);
        }
        settled(&harness.manager).await;
        assert_eq!(statuses(&drain(&mut receiver)), ["cancelled"]);

        harness.fixture.faux.append_responses(vec![answer("again")]);
        let restart = harness.manager.start(&start_payload("sq-1", "client-1"));
        assert!(restart.success, "same-id restart after cancel: {restart:?}");
        settled(&harness.manager).await;
        harness.close().await;
    }

    /// The tool declarations ride along, but a call is deactivated: the
    /// block error answers it and the follow-up turn answers from
    /// context.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tool_calls_answer_the_block_error_and_the_next_turn_answers() {
        let harness = Harness::new().await;
        let mut receiver = harness.pump.subscribe();
        let call = faux_assistant_message(
            vec![faux_tool_call(
                "python",
                serde_json::Map::new(),
                Some("call-1".to_string()),
            )],
            FauxAssistantMessageOptions {
                stop_reason: Some(StopReason::ToolUse),
                ..FauxAssistantMessageOptions::default()
            },
        );
        let follow_up = FauxResponseStep::factory(|context, _, _, _| {
            // The blocked call reached the model as the deactivated-tool
            // answer.
            let blocked = context.messages().iter().any(|message| {
                matches!(message, Message::ToolResult(result) if result.is_error
                    && result.tool_call_id == "call-1"
                    && result.content.first().is_some_and(|block|
                        matches!(block, UserContentBlock::Text(text)
                            if text.text.as_ref() == SIDE_QUESTION_TOOL_BLOCKED)))
            });
            assert!(blocked, "the block error must answer the call");
            Ok(faux_assistant_message(
                "answered from context",
                FauxAssistantMessageOptions::default(),
            ))
        });
        harness
            .fixture
            .faux
            .append_responses(vec![call.into(), follow_up]);

        let response = harness.manager.start(&start_payload("sq-1", "client-1"));
        assert!(response.success, "{response:?}");
        settled(&harness.manager).await;

        let events = drain(&mut receiver);
        assert_eq!(
            events.last().unwrap(),
            &json!({
                "id": "sq-1", "question": "what?",
                "answer": "answered from context", "status": "complete",
            })
        );
        harness.close().await;
    }

    /// A model that keeps calling deactivated tools hits the turn cap
    /// (three tool turns); the answer is the last text its turns
    /// produced.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_tool_calling_model_hits_the_turn_cap() {
        let harness = Harness::new().await;
        let mut receiver = harness.pump.subscribe();
        let turn = |text: &str| {
            faux_assistant_message(
                vec![
                    faux_text(text),
                    faux_tool_call("python", serde_json::Map::new(), Some(text.to_string())),
                ],
                FauxAssistantMessageOptions {
                    stop_reason: Some(StopReason::ToolUse),
                    ..FauxAssistantMessageOptions::default()
                },
            )
        };
        harness.fixture.faux.append_responses(vec![
            turn("first").into(),
            turn("second").into(),
            turn("third").into(),
        ]);

        let response = harness.manager.start(&start_payload("sq-1", "client-1"));
        assert!(response.success, "{response:?}");
        settled(&harness.manager).await;

        let events = drain(&mut receiver);
        assert_eq!(
            events.last().unwrap(),
            &json!({
                "id": "sq-1", "question": "what?",
                "answer": "third", "status": "complete",
            }),
            "the capped run answers the last non-empty turn text"
        );
        // Exactly the three capped turns ran.
        assert_eq!(harness.fixture.faux.state().call_count, 3);
        harness.close().await;
    }

    /// A retryable provider failure retries with the session's policy:
    /// the failed assistant turn drops and the re-run answers.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retryable_failure_drops_the_failed_turn_and_retries() {
        let harness = Harness::new().await;
        // A 1ms backoff keeps the retry deterministic-fast.
        harness
            .fixture
            .settings(&json!({ "retry": { "enabled": true, "baseDelayMs": 1, "maxRetries": 3 } }));
        let mut receiver = harness.pump.subscribe();
        let failure = faux_assistant_message(
            "",
            FauxAssistantMessageOptions {
                stop_reason: Some(StopReason::Error),
                error_message: Some("overloaded".to_string()),
                ..FauxAssistantMessageOptions::default()
            },
        );
        let retry = FauxResponseStep::factory(|context, _, _, _| {
            // The failed assistant turn did not survive into the retry.
            assert!(
                !context.messages().iter().any(|message| matches!(message,
                    Message::Assistant(assistant) if assistant.stop_reason == StopReason::Error)),
                "the failed turn must drop before the retry"
            );
            Ok(faux_assistant_message(
                "recovered",
                FauxAssistantMessageOptions::default(),
            ))
        });
        harness
            .fixture
            .faux
            .append_responses(vec![failure.into(), retry]);

        let response = harness.manager.start(&start_payload("sq-1", "client-1"));
        assert!(response.success, "{response:?}");
        settled(&harness.manager).await;

        let events = drain(&mut receiver);
        assert_eq!(
            events.last().unwrap(),
            &json!({
                "id": "sq-1", "question": "what?",
                "answer": "recovered", "status": "complete",
            })
        );
        assert_eq!(harness.fixture.faux.state().call_count, 2);
        harness.close().await;
    }
}

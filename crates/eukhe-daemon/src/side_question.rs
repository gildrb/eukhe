use eukhe_ai::utils::text::MessageContent;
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
  StopReason, TextContent, Tool, ToolCall, ToolResultMessage, UserContent, UserContentBlock,
  UserMessage,
};
use futures::StreamExt;
use serde_json::{json, Map, Value};

use crate::protocol::{response_failure, response_success, DaemonOutbound, DaemonResponse};
use crate::worker::{EventPump, HostedSession, OutboundFrame, SessionSlot};

const SIDE_QUESTION_INSTRUCTION: &str = "The user asked this via `/btw` — a temporary side thread cloned from the main conversation to answer a question without interrupting the main work. Tools (including `python`) are deactivated in this side thread and return an error if called; answer using only the conversation context above. The user may send follow-up side questions. Nothing here is added to the main session, so don't start or plan main-session work from this thread.\n\n";

/// The deactivated-tool answer a side-thread tool call reads.
const SIDE_QUESTION_TOOL_BLOCKED: &str =
  "Tools are deactivated in this side thread. Answer from the conversation context.";

/// Backstop for a model that keeps calling deactivated tools instead of answering.
const SIDE_QUESTION_MAX_TURNS: u32 = 3;

/// Prompt sent to the side run: the question wrapped in a side-question tag,
/// with the side-thread instruction prepended on the first turn.
fn side_question_prompt(question: &str, is_first_turn: bool) -> String {
  let prefix = if is_first_turn {
    SIDE_QUESTION_INSTRUCTION
  } else {
    ""
  };
  format!("<side_question>\n{prefix}{question}\n</side_question>")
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
  /// The TS status, answer (partial on abort/failure), and optional error
  /// belong to one terminal event.
  fn event(&self, request: &SideQuestionRequest) -> Value {
    let (answer, status, error) = match self {
      Self::Complete { answer } => (answer, SIDE_QUESTION_STATUS_COMPLETE, None),
      Self::Aborted { answer } => (answer, SIDE_QUESTION_STATUS_CANCELLED, None),
      Self::Failed { answer, error } => (answer, SIDE_QUESTION_STATUS_ERROR, Some(error.as_str())),
    };
    side_question_event_value(request, answer, status, error)
  }

  fn answered(answer: String) -> Self {
    if answer.is_empty() {
      Self::Failed {
        answer,
        error: "The side question ended without an answer".to_string(),
      }
    } else {
      Self::Complete { answer }
    }
  }
}

fn cx() -> &'static Context {
  &BACKGROUND_CONTEXT
}

/// Both commands identify a run by its id and the same client default.
fn run_identity(payload: &Value) -> (&str, &str) {
  let id = payload
    .get("sideQuestionId")
    .and_then(Value::as_str)
    .unwrap_or_default();
  let client = payload
    .get("clientId")
    .and_then(Value::as_str)
    .unwrap_or("anonymous");
  (id, client)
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
    const COMMAND: &str = "start_side_question";
    let fail = |message: &str| response_failure(None, COMMAND, message, None);
    let (side_question_id, client_id) = run_identity(payload);
    if side_question_id.is_empty() {
      return fail("Side question id is required");
    }
    let question = payload
      .get("question")
      .and_then(Value::as_str)
      .unwrap_or_default();
    if question.is_empty() {
      return fail("Question cannot be empty");
    }
    let Some(hosted) = self.session.get() else {
      return fail("Session is still initializing");
    };
    let previous_turns: Vec<SideQuestionTurn> = payload
      .get("previousTurns")
      .and_then(Value::as_array)
      .map_or_default(|turns| {
        turns
          .iter()
          .filter_map(|turn| serde_json::from_value(turn.clone()).ok())
          .collect()
      });

    let controller = AbortController::new();
    {
      let mut runs = self.runs.lock().unwrap();
      if self.closing.load(Ordering::SeqCst) {
        return fail(&format!(
          "Active session {} is closing",
          self.active_session_id
        ));
      }
      if runs.contains_key(side_question_id) {
        return fail(&format!("Side question already exists: {side_question_id}"));
      }
      if runs.values().any(|run| run.client_id == client_id) {
        return fail("A side question is already running for this client and session");
      }
      runs.insert(
        side_question_id.to_owned(),
        SideQuestionRun {
          client_id: client_id.to_owned(),
          abort: controller.clone(),
        },
      );
    }
    self.spawn_run(
      hosted,
      SideQuestionRequest {
        side_question_id: side_question_id.to_owned(),
        question: question.to_owned(),
        previous_turns,
      },
      controller.signal(),
    );
    response_success(None, COMMAND, None)
  }

  /// `abort_side_question` (TS handler): only the owner client can abort.
  pub(crate) fn abort(&self, payload: &Value) -> DaemonResponse {
    let (side_question_id, client_id) = run_identity(payload);
    let runs = self.runs.lock().unwrap();
    let owned = runs
      .get(side_question_id)
      .filter(|run| run.client_id == client_id);
    let aborted = if let Some(run) = owned {
      run.abort.abort(None);
      true
    } else {
      false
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
      let outcome = run_side_question(&hosted, &request, &signal, &emit_running)
        .await
        .unwrap_or_else(|error| SideQuestionOutcome::Failed {
          answer: String::new(),
          error: error.to_string(),
        });
      let event = outcome.event(&request);
      let mut runs = runs.lock().unwrap();
      runs.remove(&request.side_question_id);
      emit_side_question_frame(&events, &active_session_id, event);
    });
  }
}

/// The text blocks of an assistant message, joined.
fn assistant_text(message: &AssistantMessage) -> String {
  message.content.content_text("").into_owned()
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
) -> anyhow::Result<SideQuestionOutcome> {
  let main = hosted.main()?;
  let (agent, view) = futures::try_join!(
    main.agent(cx()),
    main.context(
      cx(),
      eukhe_durable::harness::types::ContextOptions::default()
    )
  )?;
  let Some(model) = agent.model.as_ref().and_then(|model| {
    hosted
      .deps()
      .models
      .get_model(&model.provider, &model.model_id)
  }) else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "Select a model before asking a side question"
    )));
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
    let answer: AssistantMessage = serde_json::from_value(json!({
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
    }))?;
    messages.push(Message::Assistant(answer));
  }
  messages.push(user_message(side_question_prompt(
    &request.question,
    request.previous_turns.is_empty(),
  )));

  let mut answer = String::new();
  // At the tool cap the last non-empty turn wins over the streamed partial.
  let mut last_text = None;
  let mut tool_turns = 0u32;
  let mut retries = 0u64;
  loop {
    let mut options = SimpleStreamOptions {
      reasoning: agent.thinking_level.reasoning(),
      disable_reasoning: matches!(agent.thinking_level, ModelThinkingLevel::Off),
      ..SimpleStreamOptions::default()
    };
    options.stream.request.signal = Some(signal.clone());
    let context = eukhe_types::pi_ai::Context {
      system_prompt: None,
      messages: messages.clone(),
      tools: (!tools.is_empty()).then(|| tools.clone()),
    };
    let stream =
      hosted
        .deps()
        .models
        .stream_simple(&model, context, ModelsSimpleStreamOptions::from(options));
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
      return Ok(SideQuestionOutcome::Aborted { answer });
    }
    if message.stop_reason == StopReason::Error {
      if retry.enabled
        && retries < u64::from(retry.max_retries)
        && is_retryable_assistant_error(&message)
      {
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
            return Ok(SideQuestionOutcome::Failed {
              answer,
              error: RetryWait::refusal(server_ms, cap_ms, error),
            });
          }
        };
        let cancelled = signal.cancellation_token();
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(delay as u64)) => {}
            () = cancelled.cancelled() => return Ok(SideQuestionOutcome::Aborted { answer }),
        }
        retries += 1;
        continue;
      }
      return Ok(SideQuestionOutcome::Failed {
        answer,
        error: message
          .error_message
          .unwrap_or_else(|| "Side question failed".to_string()),
      });
    }

    let mut calls = message
      .content
      .iter()
      .filter_map(|block| match block {
        AssistantContentBlock::ToolCall(call) => Some(call),
        AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_) => None,
      })
      .peekable();
    if calls.peek().is_none() {
      return Ok(SideQuestionOutcome::answered(answer));
    }
    // Tools are deactivated in this side thread: each call answers
    // the block error, and the next turn answers from context.
    let text = assistant_text(&message);
    if !text.is_empty() {
      last_text = Some(text);
    }
    tool_turns += 1;
    if tool_turns >= SIDE_QUESTION_MAX_TURNS {
      return Ok(SideQuestionOutcome::answered(last_text.unwrap_or(answer)));
    }
    messages.push(Message::Assistant(message.clone()));
    messages.extend(calls.map(|call| Message::ToolResult(blocked_result(call))));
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
#[path = "side_question_tests.rs"]
mod tests;

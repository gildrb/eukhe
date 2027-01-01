use eukhe_ai::utils::text::MessageContent;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_ai::models::ModelsSimpleStreamOptions;
use eukhe_ai::types::SimpleStreamOptions;
use eukhe_ai::utils::retry::{is_retryable_assistant_error, retry_wait, RetryDelay, RetryWait};
use eukhe_chord::context::{AbortController, AbortSignal, Context, BACKGROUND_CONTEXT};
use eukhe_types::pi_ai::{
  AssistantMessage, AssistantMessageEvent, Message, ModelThinkingLevel, StopReason, SystemMessage,
  TextContent, ToolCall, ToolResultMessage, UserContent, UserContentBlock, UserMessage,
};
use futures::StreamExt;
use serde_json::{json, Map, Value};

use crate::protocol::{response_failure, response_success, DaemonOutbound, DaemonResponse};
use crate::worker::{EventPump, HostedSession, OutboundFrame, SessionSlot};

const SIDE_QUESTION_INSTRUCTION: &str = "The user asked this via `/btw` — a temporary side thread cloned from the main conversation to answer a question without interrupting the main work. Tools (including `python`) are deactivated in this side thread and return an error if called; answer using only the conversation context above. The user may send follow-up side questions. Nothing here is added to the main session, so don't start or plan main-session work from this thread.\n\n";

const SIDE_QUESTION_TOOL_BLOCKED: &str =
  "Tools are deactivated in this side thread. Answer from the conversation context.";

const SIDE_QUESTION_MAX_TURNS: u32 = 3;

fn side_question_prompt(question: &str, is_first_turn: bool) -> String {
  let prefix = if is_first_turn {
    SIDE_QUESTION_INSTRUCTION
  } else {
    ""
  };
  format!("<side_question>\n{prefix}{question}\n</side_question>")
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SideQuestionTurn {
  pub question: String,
  pub answer: String,
}

#[derive(Debug, Clone)]
struct SideQuestionRequest {
  side_question_id: String,
  question: String,
  previous_turns: Vec<SideQuestionTurn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SideQuestionOutcome {
  Complete { answer: Arc<str> },
  Aborted { answer: Arc<str> },
  Failed { answer: Arc<str>, error: String },
}

const SIDE_QUESTION_STATUS_RUNNING: &str = "running";
const SIDE_QUESTION_STATUS_COMPLETE: &str = "complete";
const SIDE_QUESTION_STATUS_CANCELLED: &str = "cancelled";
const SIDE_QUESTION_STATUS_ERROR: &str = "error";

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
  fn event(&self, request: &SideQuestionRequest) -> Value {
    let (answer, status, error) = match self {
      Self::Complete { answer } => (answer, SIDE_QUESTION_STATUS_COMPLETE, None),
      Self::Aborted { answer } => (answer, SIDE_QUESTION_STATUS_CANCELLED, None),
      Self::Failed { answer, error } => (answer, SIDE_QUESTION_STATUS_ERROR, Some(error.as_str())),
    };
    side_question_event_value(request, answer, status, error)
  }

  fn answered(answer: Arc<str>) -> Self {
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

struct SideQuestionRun {
  client_id: String,
  abort: AbortController,
  request: Arc<SideQuestionRequest>,
  answer: Arc<str>,
}

#[derive(Default)]
struct SideQuestionRegistry {
  runs: HashMap<String, SideQuestionRun>,
  drained: Arc<tokio::sync::Notify>,
  suspensions: usize,
  closing: bool,
}

fn lock_registry(
  registry: &Mutex<SideQuestionRegistry>,
) -> std::sync::MutexGuard<'_, SideQuestionRegistry> {
  registry
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[must_use]
pub(crate) struct SideQuestionSuspension<'a>(&'a Mutex<SideQuestionRegistry>);

impl Drop for SideQuestionSuspension<'_> {
  fn drop(&mut self) {
    lock_registry(self.0).suspensions -= 1;
  }
}

pub(crate) struct SideQuestionManager {
  session: SessionSlot,
  events: Arc<EventPump>,
  active_session_id: String,
  registry: Arc<Mutex<SideQuestionRegistry>>,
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
      registry: Arc::default(),
    }
  }

  pub(crate) fn suspend(&self) -> SideQuestionSuspension<'_> {
    let mut registry = lock_registry(&self.registry);
    registry.suspensions += 1;
    for (_, run) in registry.runs.drain() {
      run.abort.abort(None);
      let event = SideQuestionOutcome::Aborted { answer: run.answer }.event(&run.request);
      emit_side_question_frame(&self.events, &self.active_session_id, event);
    }
    registry.drained.notify_waiters();
    SideQuestionSuspension(&self.registry)
  }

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
    if question.trim().is_empty() {
      return fail("Question cannot be empty");
    }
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
    let mut registry = lock_registry(&self.registry);
    if registry.suspensions != 0 {
      return fail("Session is still initializing");
    }
    let Some(hosted) = self.session.get() else {
      return fail("Session is still initializing");
    };
    if registry.closing {
      return fail(&format!(
        "Active session {} is closing",
        self.active_session_id
      ));
    }
    if registry.runs.contains_key(side_question_id) {
      return fail(&format!("Side question already exists: {side_question_id}"));
    }
    if registry.runs.values().any(|run| run.client_id == client_id) {
      return fail("A side question is already running for this client and session");
    }
    let request = Arc::new(SideQuestionRequest {
      side_question_id: side_question_id.to_owned(),
      question: question.to_owned(),
      previous_turns,
    });
    let signal = controller.signal();
    registry.runs.insert(
      side_question_id.to_owned(),
      SideQuestionRun {
        client_id: client_id.to_owned(),
        abort: controller,
        request: Arc::clone(&request),
        answer: Arc::default(),
      },
    );
    emit_side_question_frame(
      &self.events,
      &self.active_session_id,
      side_question_event_value(&request, "", SIDE_QUESTION_STATUS_RUNNING, None),
    );
    drop(registry);
    self.spawn_run(hosted, request, signal);
    response_success(None, COMMAND, None)
  }

  pub(crate) fn abort(&self, payload: &Value) -> DaemonResponse {
    let (side_question_id, client_id) = run_identity(payload);
    let registry = lock_registry(&self.registry);
    let owned = registry
      .runs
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

  pub(crate) fn abort_for_client(&self, client_id: &str) {
    let registry = lock_registry(&self.registry);
    for run in registry.runs.values() {
      if run.client_id == client_id {
        run.abort.abort(None);
      }
    }
  }

  pub(crate) fn abort_all(&self) {
    let mut registry = lock_registry(&self.registry);
    registry.closing = true;
    for run in registry.runs.values() {
      run.abort.abort(None);
    }
  }

  pub(crate) async fn abort_all_and_settle(&self, settle_timeout: Duration) {
    self.abort_all();
    let deadline = tokio::time::Instant::now() + settle_timeout;
    let drained = {
      let registry = lock_registry(&self.registry);
      if registry.runs.is_empty() {
        return;
      }
      Arc::clone(&registry.drained).notified_owned()
    };
    let _ = tokio::time::timeout_at(deadline, drained).await;
  }

  fn spawn_run(
    &self,
    hosted: Arc<HostedSession>,
    request: Arc<SideQuestionRequest>,
    signal: AbortSignal,
  ) {
    let registry = Arc::clone(&self.registry);
    let events = Arc::clone(&self.events);
    let active_session_id = self.active_session_id.clone();
    tokio::spawn(async move {
      let emit_running = |answer: &Arc<str>| {
        let mut registry = lock_registry(&registry);
        if signal.aborted() {
          return;
        }
        let Some(run) = registry.runs.get_mut(&request.side_question_id) else {
          return;
        };
        run.answer = Arc::clone(answer);
        emit_side_question_frame(
          &events,
          &active_session_id,
          side_question_event_value(&request, answer, SIDE_QUESTION_STATUS_RUNNING, None),
        );
      };
      let result = tokio::select! {
        biased;
        _ = signal.cancelled() => None,
        result = run_side_question(&hosted, &request, &signal, &emit_running) => Some(result),
      };
      let mut registry = lock_registry(&registry);
      let Some(run) = registry
        .runs
        .get(&request.side_question_id)
        .filter(|run| Arc::ptr_eq(&run.request, &request))
      else {
        return;
      };
      let outcome = match result.filter(|_| !signal.aborted()) {
        None => SideQuestionOutcome::Aborted {
          answer: Arc::clone(&run.answer),
        },
        Some(Ok(outcome)) => outcome,
        Some(Err(error)) => SideQuestionOutcome::Failed {
          answer: Arc::clone(&run.answer),
          error: error.to_string(),
        },
      };
      let event = outcome.event(&request);
      registry.runs.remove(&request.side_question_id);
      emit_side_question_frame(&events, &active_session_id, event);
      if registry.runs.is_empty() {
        registry.drained.notify_waiters();
      }
    });
  }
}

fn side_message(message: &Message) -> Message {
  let Message::System(system) = message else {
    return message.clone();
  };
  Message::System(SystemMessage {
    content: system.content.clone(),
    sections: system.sections.clone(),
    tools_added: None,
    tools_removed: None,
    timestamp: system.timestamp,
  })
}

fn update_answer(answer: &mut Arc<str>, message: &AssistantMessage) -> bool {
  let text = message.content.content_text("");
  if text == answer.as_ref() || text.trim_start().is_empty() {
    return false;
  }
  *answer = Arc::from(text.as_ref());
  true
}

fn user_message(text: String) -> Message {
  Message::User(UserMessage {
    content: UserContent::Text(text),
    timestamp: 0,
  })
}

async fn run_side_question(
  hosted: &HostedSession,
  request: &SideQuestionRequest,
  signal: &AbortSignal,
  on_update: &(dyn Fn(&Arc<str>) + Send + Sync),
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
  let retry = eukhe_durable::harness::agent::resolve_settings(Some(
    &eukhe_core::session::harness_settings(&hosted.deps().settings.manager()),
  ))
  .retry;
  let mut messages = Vec::with_capacity(2 * request.previous_turns.len() + 1);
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
      messages: view
        .messages
        .iter()
        .map(|message| side_message(message))
        .chain(messages.iter().cloned())
        .collect(),
      tools: None,
    };
    let stream =
      hosted
        .deps()
        .models
        .stream_simple(&model, context, ModelsSimpleStreamOptions::from(options));
    let mut answer = Arc::<str>::default();
    let mut events = stream.events();
    while let Some(event) = events.next().await {
      if signal.aborted() {
        return Ok(SideQuestionOutcome::Aborted { answer });
      }
      let (AssistantMessageEvent::TextDelta { partial, .. }
      | AssistantMessageEvent::TextEnd { partial, .. }) = &event
      else {
        continue;
      };
      if partial.read(|message| update_answer(&mut answer, message)) {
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
        tokio::time::sleep(Duration::from_millis(delay as u64)).await;
        retries += 1;
        continue;
      }
      return Ok(SideQuestionOutcome::Failed {
        answer,
        error: message
          .error_message
          .filter(|error| !error.trim().is_empty())
          .unwrap_or_else(|| "Side question failed".to_string()),
      });
    }

    if update_answer(&mut answer, &message) {
      on_update(&answer);
    }
    let mut calls = message.tool_calls().peekable();
    if calls.peek().is_none() {
      return Ok(SideQuestionOutcome::answered(answer));
    }
    if !answer.is_empty() {
      last_text = Some(answer);
    }
    tool_turns += 1;
    if tool_turns >= SIDE_QUESTION_MAX_TURNS {
      return Ok(SideQuestionOutcome::answered(last_text.unwrap_or_default()));
    }
    let index = messages.len();
    messages.extend(calls.map(|call| Message::ToolResult(blocked_result(call))));
    messages.insert(index, Message::Assistant(message));
  }
}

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

fn emit_side_question_frame(events: &Arc<EventPump>, active_session_id: &str, event: Value) {
  let outbound = DaemonOutbound::SideQuestionEvent {
    active_session_id: active_session_id.to_string(),
    event,
    rest: Map::default(),
  };
  match OutboundFrame::encode(outbound) {
    Ok(frame) => events.send(frame),
    Err(error) => tracing::error!(%error, "a side question frame does not serialize"),
  }
}

#[cfg(test)]
#[tokio::test]
async fn draining_wakes_all_shutdown_waiters_without_a_timer_tick() {
  let (_dir, worker) = crate::durable_test_support::created_worker("alpha", json!([])).await;
  tokio::time::pause();
  for suspend in [false, true] {
    let manager = SideQuestionManager::new(
      worker.session.clone(),
      Arc::new(EventPump::new()),
      "alpha".to_owned(),
    );
    let start = manager.start(&json!({"sideQuestionId": "sq", "question": "what?"}));
    assert!(start.success, "{start:?}");
    let now = tokio::time::Instant::now();
    let settle = || manager.abort_all_and_settle(Duration::from_secs(1));
    let waits = futures::future::join(settle(), settle());
    tokio::pin!(waits);
    assert!(futures::poll!(&mut waits).is_pending());
    let _suspension = suspend.then(|| manager.suspend());
    waits.await;
    assert!(lock_registry(&manager.registry).runs.is_empty());
    assert_eq!(tokio::time::Instant::now(), now);
  }
}

#[cfg(test)]
mod tests;

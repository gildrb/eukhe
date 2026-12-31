use std::sync::atomic::{AtomicBool, Ordering};

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_core::session::submission::withdrawn::InputTurn;
use eukhe_durable::harness::{
  AbortSubmissionResult, Conversation, Harness, InboxItem, InboxState, INBOX_DOC,
};
use eukhe_durable::types::SubmissionId;
use eukhe_types::input_origin::{InputOrigin, Report};
use serde_json::{json, Value};

use eukhe_core::orchestration::agent_messaging::{
  DEFAULT_AGENT_MESSAGE_MAX_CHARS, DEFAULT_AGENT_MESSAGE_MAX_PENDING_PER_SESSION,
  DEFAULT_AGENT_MESSAGE_RATE_LIMIT_CAPACITY, DEFAULT_AGENT_MESSAGE_RATE_LIMIT_REFILL_MS,
};

use crate::worker::durable_host::bridge::{content_preview, QueuedMode};
use crate::worker::{CommandResult, Worker, WorkerInputs};

pub(crate) struct AgentMessageIngest {
  paused: AtomicBool,
  pub(crate) deliveries: std::sync::Arc<crate::job_notices::InFlight>,
}

impl AgentMessageIngest {
  pub(crate) fn new() -> Self {
    AgentMessageIngest {
      paused: AtomicBool::new(false),
      deliveries: std::sync::Arc::default(),
    }
  }

  pub(crate) fn paused(&self) -> bool {
    self.paused.load(Ordering::SeqCst)
  }

  fn set_paused(&self, paused: bool) {
    self.paused.store(paused, Ordering::SeqCst);
  }
}

impl Default for AgentMessageIngest {
  fn default() -> Self {
    Self::new()
  }
}

struct QueuedSubmission {
  id: SubmissionId,
  input: bool,
  request_id: String,
}

async fn queued_submissions(
  harness: &Harness,
  main: &Conversation,
) -> anyhow::Result<Vec<QueuedSubmission>> {
  let cx = &BACKGROUND_CONTEXT;
  let Some(value) = harness.snapshot(&INBOX_DOC, main.id(), cx).await? else {
    return Ok(Vec::new());
  };
  let inbox: InboxState = from_json(&JsonValue::Object(value))?;
  let mut queued = Vec::new();
  for item in inbox.items {
    let (id, input) = match item {
      InboxItem::Steer { id, .. } | InboxItem::FollowUp { id, .. } => (id, true),
      InboxItem::Write { id, .. } => (id, false),
    };
    let Some(handle) = harness.submission(id, cx).await? else {
      continue;
    };
    let Some(request_id) = handle.status(cx).await?.request_id else {
      continue;
    };
    queued.push(QueuedSubmission {
      id,
      input,
      request_id,
    });
  }
  Ok(queued)
}

/// # Errors
pub(crate) async fn any_queued(
  harness: &Harness,
  main: &Conversation,
  mut select: impl FnMut(&str) -> bool,
) -> anyhow::Result<bool> {
  Ok(
    queued_submissions(harness, main)
      .await?
      .iter()
      .any(|queued| select(&queued.request_id)),
  )
}

/// # Errors
pub(crate) async fn withdraw_queued(
  harness: &Harness,
  main: &Conversation,
  mut select: impl FnMut(&str) -> bool,
) -> anyhow::Result<bool> {
  let mut withdrawn = false;
  for queued in queued_submissions(harness, main).await? {
    if !select(&queued.request_id) {
      continue;
    }
    match harness
      .abort_submission(queued.id, Some(main.id()), &BACKGROUND_CONTEXT)
      .await?
    {
      AbortSubmissionResult::Aborted => withdrawn |= queued.input,
      AbortSubmissionResult::AlreadyPlaced
      | AbortSubmissionResult::Settled
      | AbortSubmissionResult::NotFound => {}
    }
  }
  Ok(withdrawn)
}

impl Worker {
  fn agent_message_safety_status(&self) -> Value {
    json!({
        "paused": self.agent_messages.paused(),
        "maxMessageChars": DEFAULT_AGENT_MESSAGE_MAX_CHARS,
        "maxPendingPerSession": DEFAULT_AGENT_MESSAGE_MAX_PENDING_PER_SESSION,
        "rateLimitCapacity": DEFAULT_AGENT_MESSAGE_RATE_LIMIT_CAPACITY,
        "rateLimitRefillMs": DEFAULT_AGENT_MESSAGE_RATE_LIMIT_REFILL_MS,
    })
  }

  pub(crate) fn handle_agent_messages_status(&self) -> CommandResult {
    self.ready_session()?;
    Ok(Some(self.agent_message_safety_status()))
  }

  pub(crate) async fn handle_agent_messages_pause(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    self.agent_messages.set_paused(true);
    self.clear_queued_agent_messages(&hosted).await?;
    Ok(Some(self.agent_message_safety_status()))
  }

  pub(crate) fn handle_agent_messages_resume(&self) -> CommandResult {
    self.ready_session()?;
    self.agent_messages.set_paused(false);
    Ok(Some(self.agent_message_safety_status()))
  }

  pub(crate) async fn handle_agent_messages_clear(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    Ok(Some(self.clear_queued_agent_messages(&hosted).await?))
  }

  async fn clear_queued_agent_messages(
    &self,
    hosted: &crate::worker::HostedSession,
  ) -> anyhow::Result<Value> {
    let inputs = WorkerInputs::new(hosted, &self.core, &self.events)?;
    let turn = InputTurn::enter(&inputs).await;
    let withdrawn = turn
      .clear(inputs.inbox().await?, |input| {
        matches!(
          input.origin,
          InputOrigin::Report {
            report: Report::AgentMessage { .. }
          }
        )
      })
      .await?;
    let (steering, follow_up) = QueuedMode::split(
      withdrawn
        .into_iter()
        .map(|input| (input.mode, content_preview(&input.content))),
    );
    Ok(json!({ "steering": steering, "followUp": follow_up }))
  }
}

#[cfg(test)]
mod tests;

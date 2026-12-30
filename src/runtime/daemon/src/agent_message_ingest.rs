use std::sync::atomic::{AtomicBool, Ordering};

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_durable::harness::{
  AbortSubmissionResult, Conversation, Harness, InboxItem, InboxState, INBOX_DOC,
};
use eukhe_durable::types::SubmissionId;
use eukhe_types::pi_ai::UserContent;
use serde_json::{json, Value};

use eukhe_core::orchestration::agent_messaging::{
  DEFAULT_AGENT_MESSAGE_MAX_CHARS, DEFAULT_AGENT_MESSAGE_MAX_PENDING_PER_SESSION,
  DEFAULT_AGENT_MESSAGE_RATE_LIMIT_CAPACITY, DEFAULT_AGENT_MESSAGE_RATE_LIMIT_REFILL_MS,
};

use crate::worker::durable_host::bridge::content_preview;
use crate::worker::{CommandResult, HostedSession, Worker};

const AGENT_MESSAGE_REQUEST_PREFIX: &str = "agent-message:";

pub(crate) struct AgentMessageIngest {
  paused: AtomicBool,
}

impl AgentMessageIngest {
  pub(crate) fn new() -> Self {
    AgentMessageIngest {
      paused: AtomicBool::new(false),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WithdrawnLane {
  Steer,
  FollowUp,
  Write,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Withdrawn {
  pub(crate) request_id: String,
  pub(crate) lane: WithdrawnLane,
  pub(crate) text: String,
}

struct QueuedSubmission {
  id: SubmissionId,
  lane: WithdrawnLane,
  content: Option<UserContent>,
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
    let (id, lane, content): (SubmissionId, WithdrawnLane, Option<UserContent>) = match item {
      InboxItem::Steer { id, content, .. } => (id, WithdrawnLane::Steer, Some(content)),
      InboxItem::FollowUp { id, content, .. } => (id, WithdrawnLane::FollowUp, Some(content)),
      InboxItem::Write { id, .. } => (id, WithdrawnLane::Write, None),
    };
    let Some(handle) = harness.submission(id, cx).await? else {
      continue;
    };
    let Some(request_id) = handle.status(cx).await?.request_id else {
      continue;
    };
    queued.push(QueuedSubmission {
      id,
      lane,
      content,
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
) -> anyhow::Result<Vec<Withdrawn>> {
  let mut withdrawn = Vec::new();
  for queued in queued_submissions(harness, main).await? {
    if !select(&queued.request_id) {
      continue;
    }
    match harness
      .abort_submission(queued.id, Some(main.id()), &BACKGROUND_CONTEXT)
      .await?
    {
      AbortSubmissionResult::Aborted => withdrawn.push(Withdrawn {
        request_id: queued.request_id,
        lane: queued.lane,
        text: queued.content.as_ref().map_or_default(content_preview),
      }),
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
    clear_queued_agent_messages(&hosted).await?;
    Ok(Some(self.agent_message_safety_status()))
  }

  pub(crate) fn handle_agent_messages_resume(&self) -> CommandResult {
    self.ready_session()?;
    self.agent_messages.set_paused(false);
    Ok(Some(self.agent_message_safety_status()))
  }

  pub(crate) async fn handle_agent_messages_clear(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    Ok(Some(clear_queued_agent_messages(&hosted).await?))
  }
}

async fn clear_queued_agent_messages(hosted: &HostedSession) -> anyhow::Result<Value> {
  let withdrawn = withdraw_queued(hosted.harness(), &hosted.main()?, |request_id| {
    request_id.starts_with(AGENT_MESSAGE_REQUEST_PREFIX)
  })
  .await?;
  let texts = |lane: WithdrawnLane| {
    withdrawn
      .iter()
      .filter(|item| item.lane == lane)
      .map(|item| item.text.clone())
      .collect::<Vec<_>>()
  };
  Ok(json!({
      "steering": texts(WithdrawnLane::Steer),
      "followUp": texts(WithdrawnLane::FollowUp),
  }))
}

#[cfg(test)]
mod tests;

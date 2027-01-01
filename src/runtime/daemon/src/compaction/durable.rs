use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_core::session::context::compaction::compaction_summary_text;
use eukhe_core::session::HostDeps;
use eukhe_durable::entries::COMPACTION_ENTRY;
use eukhe_durable::errors::ConversationBusy;
use eukhe_durable::harness::agent::resolve_settings;
use eukhe_durable::harness::compaction::select_cut;
use eukhe_durable::harness::types::{
  CompactionResult, ContextView, InputSubmissionDraft, WhenBusy,
};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery, Harness, LiveState, LIVE_DOC};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::SubmissionState;
use eukhe_durable::types::{
  DocumentReaderExt, EntryId, EntryRecord, TaskId, TaskOutcome, WriteSubmission,
};
use eukhe_tokens::Tokenizer;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::UserContent;

use crate::worker::durable_host::bridge::{inbox_previews, stop_turn, QueuedInput};
use crate::worker::durable_host::wire_messages::assistant_context_tokens;

pub(crate) const TOO_SHORT_TO_COMPACT: &str =
  "Session is too short to compact -- try again once it grows";
pub(crate) const ALREADY_COMPACTED: &str = "Already compacted";
pub(crate) const COMPACTION_CANCELLED: &str = "Compaction cancelled";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ManualCompactionError {
  #[error("{0}")]
  Skipped(&'static str),
  #[error("{COMPACTION_CANCELLED}")]
  Aborted,
  #[error("{0}")]
  Failed(String),
}

impl ManualCompactionError {
  fn session(error: &SessionError) -> Self {
    Self::Failed(error.to_string())
  }
}

fn already_compacted(view: &ContextView) -> bool {
  view.head.as_deref().is_some_and(|head| {
    COMPACTION_ENTRY.is(Some(head)) && view.entries.iter().all(|entry| entry.id <= head.id)
  })
}

/// # Errors
pub(crate) async fn run_manual_compaction(
  harness: &Harness,
  deps: &HostDeps,
  conversation: &Conversation,
  instructions: Option<String>,
  cx: &Context,
) -> Result<eukhe_types::daemon::CompactionResult, ManualCompactionError> {
  let view = conversation
    .context(cx, eukhe_durable::harness::types::ContextOptions::default())
    .await
    .map_err(|error| ManualCompactionError::session(&error))?;
  if already_compacted(&view) {
    return Err(ManualCompactionError::Skipped(ALREADY_COMPACTED));
  }
  let model = conversation
    .agent(cx)
    .await
    .map_err(|error| ManualCompactionError::session(&error))?
    .model
    .and_then(|model| deps.models.get_model(&model.provider, &model.model_id));
  let window = model.as_ref().map_or(0, |model| model.context_window);
  let tokenizer = model
    .as_ref()
    .map_or_else(Tokenizer::unknown_model, model_tokenizer);
  let policy = resolve_settings(Some(&deps.settings.harness())).compaction;
  if select_cut(&view, &policy, window, &tokenizer).is_none() {
    return Err(ManualCompactionError::Skipped(TOO_SHORT_TO_COMPACT));
  }
  let task = conversation
    .compact(instructions, cx)
    .await
    .map_err(|error| ManualCompactionError::session(&error))?;
  let tokens_before = view
    .entries
    .iter()
    .rev()
    .find_map(|entry| assistant_context_tokens(entry))
    .unwrap_or(0);
  let settled = harness
    .wait_for_task(task, cx)
    .await
    .map_err(|error| ManualCompactionError::session(&error))?;
  let result: CompactionResult = match settled.outcome {
    TaskOutcome::Completed { result } => {
      from_json(&result).map_err(|error| ManualCompactionError::Failed(error.to_string()))?
    }
    TaskOutcome::Aborted { .. } => return Err(ManualCompactionError::Aborted),
    TaskOutcome::Failed { error, .. } | TaskOutcome::Faulted { error } => {
      return Err(ManualCompactionError::Failed(error.message));
    }
    TaskOutcome::Orphaned { reason } => return Err(ManualCompactionError::Failed(reason)),
  };
  let entry_id = summary_entry_id(harness, &result, cx).await?;
  let Some(entry_id) = entry_id else {
    return Err(ManualCompactionError::Skipped(ALREADY_COMPACTED));
  };
  let Some(entry) = read_entry(conversation, entry_id, cx)
    .await
    .map_err(|error| ManualCompactionError::session(&error))?
  else {
    return Err(::core::convert::Into::into({
      ManualCompactionError::Failed(format!("compaction entry {entry_id} is missing"))
    }));
  };
  Ok(eukhe_types::daemon::CompactionResult {
    summary: compaction_summary_text(&entry)
      .map_err(|error| ManualCompactionError::Failed(error.to_string()))?,
    first_kept_entry_id: entry.head.map(|head| head.to_string()),
    tokens_before,
  })
}

async fn summary_entry_id(
  harness: &Harness,
  result: &CompactionResult,
  cx: &Context,
) -> Result<Option<EntryId>, ManualCompactionError> {
  if let Some(entry_id) = result.entry_id {
    return Ok(Some(entry_id));
  }
  let Some(submission_id) = result.submission_id else {
    return Ok(None);
  };
  let Some(handle) = harness
    .submission(submission_id, cx)
    .await
    .map_err(|error| ManualCompactionError::session(&error))?
  else {
    return Err(::core::convert::Into::into({
      ManualCompactionError::Failed(format!("compaction submission {submission_id} is missing"))
    }));
  };
  let settled = handle
    .wait(cx)
    .await
    .map_err(|error| ManualCompactionError::session(&error))?;
  match &settled.record().state {
    SubmissionState::Write(WriteSubmission::Done { entry }) => Ok(Some(*entry)),
    SubmissionState::Write(WriteSubmission::Unanswered { .. }) => Ok(None),
    SubmissionState::Write(WriteSubmission::Queued) | SubmissionState::Input(_) => {
      Err(ManualCompactionError::Failed(format!(
        "compaction submission {submission_id} settled without an entry"
      )))
    }
  }
}

pub(crate) async fn read_entry(
  conversation: &Conversation,
  id: EntryId,
  cx: &Context,
) -> SessionResult<Option<EntryRecord>> {
  let page = conversation
    .entries(
      ConversationEntryQuery {
        min_entry_id: Some(id),
        max_entry_id: Some(id),
        order: None,
      },
      1,
      None,
      cx,
    )
    .await?;
  Ok(page.items.into_iter().find(|entry| entry.id == id))
}

/// # Errors
pub(crate) async fn abort_compactions(
  harness: &Harness,
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<Vec<TaskId>> {
  let live: LiveState =
    if let Some(value) = harness.snapshot(&LIVE_DOC, conversation.id(), cx).await? {
      from_json(&JsonValue::Object(value))?
    } else {
      LiveState::default()
    };
  let tasks: Vec<TaskId> = live
    .compactions
    .unwrap_or_default()
    .iter()
    .map(|status| status.task_id)
    .collect();
  for task in &tasks {
    harness.abort_task(*task, cx).await?;
  }
  Ok(tasks)
}

pub(crate) const AUTO_CONTINUE_PROMPT: &str = "Resume the user's latest intent. Re-read kept recent messages above the summary to confirm the latest request. If it supersedes earlier plans in the summary, follow it. If no work remains, say so briefly; do not invent work.";

/// # Errors
pub(crate) async fn interrupt_turn(
  harness: &Harness,
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<Vec<QueuedInput>> {
  let queued = inbox_previews(harness, conversation.id(), cx).await?;
  stop_turn(conversation, cx).await?;
  Ok(queued)
}

pub(crate) fn resumes_interrupted_turn(
  outcome: &Result<eukhe_types::daemon::CompactionResult, ManualCompactionError>,
) -> bool {
  matches!(outcome, Ok(_) | Err(ManualCompactionError::Skipped(_)))
}

/// # Errors
pub(crate) async fn submit_auto_continue(
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<bool> {
  let draft = InputSubmissionDraft {
    request_id: None,
    content: UserContent::Text(AUTO_CONTINUE_PROMPT.to_owned()),
    when_busy: Some(WhenBusy::Reject),
    origin: InputOrigin::CompactionResume,
    entry: None,
  };
  match conversation.submit(draft, cx).await {
    Ok(_) => Ok(true),
    Err(SessionError::Other(inner)) if inner.downcast_ref::<ConversationBusy>().is_some() => {
      Ok(false)
    }
    Err(error) => Err(error),
  }
}

#[cfg(test)]
mod tests;

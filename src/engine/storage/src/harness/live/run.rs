use eukhe_chord::delta::Draft;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_types::pi_ai::{AssistantMessage, Message, StopReason};
use serde::{Deserialize, Serialize};

use super::{add_compaction_status, child_draft, run_task_id, CompactionStatus, LiveRun, LIVE_DOC};
use crate::entries::ASSISTANT_ENTRY;
use crate::harness::generation::Replies;
use crate::harness::inbox::{BoundaryResult, HumanInput};
use crate::harness::types::{CompactionReason, CompactionResult};
use crate::harness::usage::{record_usage, UsageBucket};
use crate::session::{SessionError, SessionResult, Tx};
use crate::tasks::AnyTask;
use crate::types::{
  ConversationId, NoData, SubmissionId, TaskId, TaskOptions, TaskOwnership, TypedEntry,
  TypedEntryDraft,
};

/// # Errors
pub(crate) fn timestamp(now: f64) -> SessionResult<u64> {
  let integral = now.fract() == 0.0 && (0.0..=eukhe_chord::json::MAX_SAFE_INTEGER).contains(&now);
  if !integral {
    return Err(SessionError::type_error(format!(
      "Timestamp {now} is not a non-negative integer"
    )));
  }
  #[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "checked above: a non-negative integer within 2^53"
  )]
  Ok(now as u64)
}

/// # Errors
pub async fn start_run(
  tx: &Tx,
  generation: &AnyTask,
  conversation_id: ConversationId,
  live: &Draft,
  inputs: Vec<SubmissionId>,
  human: Option<HumanInput>,
) -> SessionResult<()> {
  let task_id = create_generation(tx, generation, conversation_id, JsonValue::object()).await?;
  let run = LiveRun {
    task_id,
    inputs,
    replies: (human == Some(HumanInput::Custom)).then_some(Replies::Silent(0)),
  };
  live.set("run", to_json(&run)?)?;
  Ok(())
}

impl BoundaryResult {
  pub(crate) async fn start_next(
    self,
    tx: &Tx,
    generation: &AnyTask,
    conversation_id: ConversationId,
    live: &Draft,
  ) -> SessionResult<()> {
    if self.users.is_empty() {
      return Ok(());
    }
    start_run(
      tx,
      generation,
      conversation_id,
      live,
      self.users,
      self.human,
    )
    .await
  }
}

/// # Errors
pub async fn create_generation(
  tx: &Tx,
  generation: &AnyTask,
  conversation_id: ConversationId,
  input: JsonValue,
) -> SessionResult<TaskId> {
  tx.create_task(
    generation.as_definition_ref(),
    input,
    TaskOptions {
      ownership: TaskOwnership::Conversation,
      conversation_id: Some(conversation_id),
      background: None,
      abandon_on_restart: None,
    },
  )
  .await
}

/// # Errors
pub fn hand_over(live: &Draft, from: TaskId, to: TaskId) -> SessionResult<()> {
  if run_task_id(live)? == Some(from) {
    live.child("run")?.set("taskId", to_json(&to)?)?;
  }
  Ok(())
}

/// # Errors
pub async fn convert_partial(
  tx: &Tx,
  live: &Draft,
  conversation_id: ConversationId,
) -> SessionResult<()> {
  let Some(generation) = child_draft(live, "generation")? else {
    return Ok(());
  };
  let Some(partial) = generation.get("message")? else {
    return Ok(());
  };
  let mut message: AssistantMessage = from_json(&partial.to_value()?)?;
  message.stop_reason = StopReason::Aborted;
  append_assistant(tx, conversation_id, message).await?;
  Ok(())
}

/// # Errors
pub async fn append_assistant(
  tx: &Tx,
  conversation_id: ConversationId,
  message: AssistantMessage,
) -> SessionResult<TypedEntry<NoData>> {
  let key = format!("{}/{}", message.provider, message.model);
  record_usage(
    tx,
    conversation_id,
    UsageBucket::Models,
    &key,
    &message.usage,
  )
  .await?;
  tx.append_typed_entry(
    &ASSISTANT_ENTRY,
    conversation_id,
    TypedEntryDraft {
      model: Some(vec![Message::Assistant(message)]),
      ..TypedEntryDraft::default()
    },
  )
  .await
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionInput {
  pub reason: CompactionReason,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub instructions: Option<String>,
}

/// # Errors
pub async fn create_compaction(
  tx: &Tx,
  compaction: &AnyTask,
  conversation_id: ConversationId,
  input: CompactionInput,
  owner: Option<TaskId>,
) -> SessionResult<TaskId<CompactionResult>> {
  let ownership = if let Some(task_id) = owner {
    TaskOwnership::Task { task_id }
  } else {
    TaskOwnership::Conversation
  };
  let background = owner.is_none() && input.reason != CompactionReason::Manual;
  let task_id = tx
    .create_task(
      compaction.as_definition_ref(),
      to_json(&input)?,
      TaskOptions {
        ownership,
        conversation_id: Some(conversation_id),
        background: Some(background),
        abandon_on_restart: None,
      },
    )
    .await?;
  let status = CompactionStatus {
    task_id,
    reason: input.reason,
    blocking: owner.is_some(),
    attempt: 1,
    retry: None,
  };
  add_compaction_status(&tx.doc(&LIVE_DOC, conversation_id).await?, &status)?;
  Ok(TaskId::from_number(task_id.get()))
}

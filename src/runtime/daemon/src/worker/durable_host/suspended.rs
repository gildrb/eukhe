use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json, JsonObject, JsonValue};
use eukhe_core::session::submission::hosted::HeldInput;
use eukhe_core::session::submission::withdrawn::{DeferredInput, Withdrawn};
use eukhe_durable::documents::{CallbackError, ConversationDoc, DocDefinition};
use eukhe_durable::harness::json::assign_json;
use eukhe_durable::harness::types::{InputEntry, InputSubmissionDraft};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{CheckpointInfo, ConversationId, DocumentReaderExt, LatestFork};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::UserContent;
use serde::{Deserialize, Serialize};

use super::bridge::{content_preview, QueuedInput, QueuedMode};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct WithdrawnInput {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) id: Option<eukhe_durable::types::SubmissionId>,
  pub(crate) mode: QueuedMode,
  pub(crate) content: UserContent,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) entry: Option<InputEntry>,
  pub(crate) origin: InputOrigin,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) request: Option<String>,
}

impl From<&QueuedInput> for WithdrawnInput {
  fn from(input: &QueuedInput) -> Self {
    Self {
      id: input.id,
      mode: input.mode,
      content: input.content.clone(),
      entry: input.entry.clone(),
      origin: input.origin.clone(),
      request: input.request.clone(),
    }
  }
}

impl From<QueuedInput> for WithdrawnInput {
  fn from(input: QueuedInput) -> Self {
    Self {
      id: input.id,
      mode: input.mode,
      content: input.content,
      entry: input.entry,
      origin: input.origin,
      request: input.request,
    }
  }
}

#[must_use]
pub(crate) fn resubmit_request(id: eukhe_durable::types::SubmissionId) -> String {
  format!("resubmit:{id}")
}

impl WithdrawnInput {
  #[must_use]
  pub(crate) fn queued(&self) -> QueuedInput {
    QueuedInput {
      id: self.id,
      mode: self.mode,
      text: content_preview(&self.content),
      content: self.content.clone(),
      entry: self.entry.clone(),
      origin: self.origin.clone(),
      request: self
        .request
        .clone()
        .or_else(|| self.id.map(resubmit_request)),
    }
  }
}

impl From<HeldInput> for WithdrawnInput {
  fn from(input: HeldInput) -> Self {
    Self {
      id: None,
      mode: input.mode.into(),
      content: input.content,
      entry: input.entry,
      origin: input.origin,
      request: Some(input.request),
    }
  }
}

impl DeferredInput for WithdrawnInput {
  fn submission(&self) -> Option<eukhe_durable::types::SubmissionId> {
    self.id
  }

  fn request(&self) -> Option<&str> {
    self.request.as_deref()
  }

  fn into_draft(self) -> InputSubmissionDraft {
    InputSubmissionDraft {
      request_id: self.request.or_else(|| self.id.map(resubmit_request)),
      content: self.content,
      when_busy: Some(self.mode.into()),
      origin: self.origin,
      entry: self.entry,
    }
  }
}

pub(crate) type SuspendedState = Withdrawn<WithdrawnInput>;

fn suspended_checkpoint_when(
  value: &JsonObject,
  _ops: &[eukhe_chord::delta::Op],
  _info: CheckpointInfo,
) -> bool {
  let empty = |key: &str| {
    value
      .get(key)
      .and_then(JsonValue::as_array)
      .is_some_and(<[JsonValue]>::is_empty)
  };
  empty("suspended") && empty("held")
}

fn migrate_suspended(value: &JsonObject, _from: u64) -> Result<SuspendedState, CallbackError> {
  let origin = to_json(&InputOrigin::User)?;
  let mut value = value.clone();
  for list in ["suspended", "held"] {
    let Some(inputs) = value.get_mut(list).and_then(JsonValue::as_array_mut) else {
      continue;
    };
    for input in inputs {
      input
        .as_object_mut()
        .ok_or("eukhe.daemon.suspended input is not an object")?
        .insert("origin", origin.clone());
    }
  }
  Ok(from_json(&JsonValue::Object(Arc::new(value)))?)
}

/// The conversation-scope `eukhe.daemon.suspended` document (version 2).
static SUSPENDED_DOC: ConversationDoc<SuspendedState> = if let Ok(token) = ConversationDoc::define(
  DocDefinition {
    kind: "eukhe.daemon.suspended",
    version: 2,
    initial: SuspendedState::default,
    migrate: Some(migrate_suspended),
    checkpoint_when: Some(suspended_checkpoint_when),
  },
  LatestFork::Current,
) {
  token
} else {
  panic!("eukhe.daemon.suspended has a valid version")
};

/// # Errors
pub(crate) async fn read_suspended(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<SuspendedState> {
  if let Some(value) = harness
    .snapshot(&SUSPENDED_DOC, conversation_id, cx)
    .await?
  {
    from_json(&JsonValue::Object(value)).map_err(SessionError::other)
  } else {
    Ok(SuspendedState::default())
  }
}

/// # Errors
pub(crate) async fn write_suspended(
  harness: &Harness,
  conversation_id: ConversationId,
  state: &SuspendedState,
  cx: &Context,
) -> SessionResult<()> {
  let suspended = to_json(&state.suspended).map_err(SessionError::other)?;
  let held = to_json(&state.held).map_err(SessionError::other)?;
  harness
    .commit(
      move |tx| async move {
        let draft = tx.doc(&SUSPENDED_DOC, conversation_id).await?;
        assign_json(&draft, "suspended", &suspended)?;
        assign_json(&draft, "held", &held)?;
        Ok(())
      },
      cx,
    )
    .await
}

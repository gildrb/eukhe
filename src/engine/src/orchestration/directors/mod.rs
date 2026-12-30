mod pending;
mod progress;
mod stack;
mod work_left;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod work_left_tests;

use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, JsonObject, JsonValue};
use eukhe_durable::documents::{CallbackError, DocDefinition, RewindableConversationDoc};
use eukhe_durable::harness::types::ForcedTool;
use eukhe_durable::harness::Harness;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, DocumentReader, RewindableFork, SubmissionId};
use serde::{Deserialize, Serialize};

pub(crate) use pending::pending_work_hook;
pub(crate) use progress::{compared, stall_check, Last, Stall};
pub use stack::{End, Layer, LayerKind, Loop, Verdict};
pub use work_left::{
  entry_acted, extension as work_left_extension, run_left, tool_acted, FoundLeft, WorkLeftOutcome,
  WorkLeftRecord,
};
pub(crate) use work_left::{
  found_left, judge_answer, left_continuation, left_notice, newest_input, read_work,
};

use crate::orchestration::autonomous::{conversation_of, open_doc, read_doc, write_doc};
use crate::resources::settings::Settings;

pub const DEFAULT_STACK_CAP: usize = 8;

pub const RESERVED_LAYERS: usize = 1;

pub const DIRECTOR_NOTICE_CUSTOM_TYPE: &str = "eukhe.director";

pub const DEFAULT_MAX_STEPS: u64 = 200;

pub const DEFAULT_STALL_STEPS: u64 = 3;

fn migrate_directors(value: &JsonObject, _from: u64) -> Result<DirectorState, CallbackError> {
  let mut value = value.clone();
  if let Some(JsonValue::Array(stack)) = value.get_mut("stack") {
    Arc::make_mut(stack).retain(|layer| {
      layer
        .get("kind")
        .and_then(|kind| kind.get("type"))
        .and_then(JsonValue::as_str)
        != Some("goal")
    });
  }
  Ok(from_json(&JsonValue::Object(Arc::new(value)))?)
}

/// The Director stack of one conversation.
pub static DIRECTORS_DOC: RewindableConversationDoc<DirectorState> = if let Ok(token) =
  RewindableConversationDoc::define(
    DocDefinition {
      kind: "eukhe.directors",
      version: 2,
      initial: DirectorState::default,
      migrate: Some(migrate_directors),
      checkpoint_when: Some(|_, _, _| true),
    },
    RewindableFork::AsOf,
  ) {
  token
} else {
  panic!("eukhe.directors has a valid version")
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectorState {
  #[serde(default)]
  pub stack: Vec<Layer>,
  #[serde(default, rename = "loop", skip_serializing_if = "Option::is_none")]
  pub run: Option<RunLoop>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub work_left: Option<WorkLeftRecord>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub found_left: Option<FoundLeft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunLoop {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub input: Option<SubmissionId>,
  pub left: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub end: Option<End>,
}

impl DirectorState {
  #[must_use]
  pub fn forced_tool(&self) -> Option<ForcedTool> {
    self.stack.iter().rev().find_map(|layer| match &layer.kind {
      LayerKind::ForceTool {
        tool,
        tries,
        called: false,
        ..
      } => Some(ForcedTool {
        tool: tool.clone(),
        retries: *tries,
      }),
      LayerKind::ForceTool { called: true, .. }
      | LayerKind::Autonomous
      | LayerKind::Reminder { .. } => None,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectorLimits {
  pub stack_cap: usize,
  pub max_steps: u64,
  pub stall_steps: u64,
}

impl Default for DirectorLimits {
  fn default() -> Self {
    Self {
      stack_cap: DEFAULT_STACK_CAP,
      max_steps: DEFAULT_MAX_STEPS,
      stall_steps: DEFAULT_STALL_STEPS,
    }
  }
}

impl DirectorLimits {
  #[must_use]
  pub fn bound(self) -> usize {
    self.stack_cap.saturating_add(RESERVED_LAYERS)
  }

  #[must_use]
  pub fn of(settings: &Settings) -> Self {
    let directors = settings.directors.as_ref();
    Self {
      stack_cap: directors
        .and_then(|directors| directors.stack_cap)
        .filter(|cap| *cap > 0)
        .map_or(DEFAULT_STACK_CAP, |cap| {
          usize::try_from(cap).unwrap_or(usize::MAX)
        }),
      max_steps: directors
        .and_then(|directors| directors.max_steps)
        .filter(|steps| *steps > 0)
        .unwrap_or(DEFAULT_MAX_STEPS),
      stall_steps: directors
        .and_then(|directors| directors.stall_steps)
        .filter(|steps| *steps > 0)
        .unwrap_or(DEFAULT_STALL_STEPS),
    }
  }
}

/// # Errors
#[tracing::instrument(skip_all)]
pub async fn director_state(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<DirectorState> {
  Ok(
    read_doc(reader, &DIRECTORS_DOC, conversation_id, cx)
      .await?
      .unwrap_or_default(),
  )
}

/// # Errors
#[tracing::instrument(skip_all)]
pub async fn push_director(
  harness: &Harness,
  conversation_id: ConversationId,
  layer: Layer,
  limits: DirectorLimits,
  cx: &Context,
) -> SessionResult<DirectorState> {
  conversation_of(harness, conversation_id, cx)
    .await?
    .commit(
      move |tx| async move {
        let (draft, mut state) = open_doc(&tx, &DIRECTORS_DOC, conversation_id).await?;
        let refusal = if layer.kind.is_pushed() {
          let pushed = state
            .stack
            .iter()
            .filter(|held| held.kind.is_pushed())
            .count();
          (pushed >= limits.stack_cap).then(|| {
            format!(
              "The Director stack is full: {} reminders and forced calls (directors.stackCap)",
              limits.stack_cap
            )
          })
        } else {
          state
            .stack
            .iter()
            .any(|held| held.kind == layer.kind)
            .then(|| format!("The Director stack holds a {:?} layer already", layer.kind))
        };
        if let Some(refusal) = refusal {
          return Err(SessionError::error(refusal));
        }
        state.stack.push(layer);
        write_doc(&draft, &state)?;
        Ok(state)
      },
      cx,
    )
    .await
}

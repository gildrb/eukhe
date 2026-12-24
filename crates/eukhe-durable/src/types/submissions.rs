use eukhe_chord::json::JsonValue;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ids::{ConversationId, EntryId, SubmissionId};
use super::json_serde::{forbidden, present, required};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubmissionType {
  Input,
  Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubmissionStatus {
  Queued,
  Placed,
  Done,
  Unanswered,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InputSubmission {
  Queued,
  Placed {
    entry: EntryId,
  },
  Done {
    entry: EntryId,
    answer: EntryId,
  },
  Unanswered {
    entry: Option<EntryId>,
    reason: String,
    detail: Option<JsonValue>,
  },
}

#[derive(Debug, Clone, PartialEq)]
pub enum WriteSubmission {
  Queued,
  Done {
    entry: EntryId,
  },
  Unanswered {
    reason: String,
    detail: Option<JsonValue>,
  },
}

#[derive(Debug, Clone, PartialEq)]
pub enum SubmissionState {
  Input(InputSubmission),
  Write(WriteSubmission),
}

impl SubmissionState {
  #[must_use]
  pub fn submission_type(&self) -> SubmissionType {
    match self {
      Self::Input(_) => SubmissionType::Input,
      Self::Write(_) => SubmissionType::Write,
    }
  }

  #[must_use]
  pub fn status(&self) -> SubmissionStatus {
    match self {
      Self::Input(InputSubmission::Queued) | Self::Write(WriteSubmission::Queued) => {
        SubmissionStatus::Queued
      }
      Self::Input(InputSubmission::Placed { .. }) => SubmissionStatus::Placed,
      Self::Input(InputSubmission::Done { .. }) | Self::Write(WriteSubmission::Done { .. }) => {
        SubmissionStatus::Done
      }
      Self::Input(InputSubmission::Unanswered { .. })
      | Self::Write(WriteSubmission::Unanswered { .. }) => SubmissionStatus::Unanswered,
    }
  }

  #[must_use]
  pub fn entry(&self) -> Option<EntryId> {
    match self {
      Self::Input(InputSubmission::Placed { entry } | InputSubmission::Done { entry, .. })
      | Self::Write(WriteSubmission::Done { entry }) => Some(*entry),
      Self::Input(InputSubmission::Unanswered { entry, .. }) => *entry,
      Self::Input(InputSubmission::Queued)
      | Self::Write(WriteSubmission::Queued | WriteSubmission::Unanswered { .. }) => None,
    }
  }

  #[must_use]
  pub fn answer(&self) -> Option<EntryId> {
    match self {
      Self::Input(InputSubmission::Done { answer, .. }) => Some(*answer),
      Self::Input(_) | Self::Write(_) => None,
    }
  }

  #[must_use]
  pub fn reason(&self) -> Option<&str> {
    self.unanswered().map(|(reason, _)| reason)
  }

  #[must_use]
  pub fn detail(&self) -> Option<&JsonValue> {
    self.unanswered().and_then(|(_, detail)| detail)
  }

  fn unanswered(&self) -> Option<(&str, Option<&JsonValue>)> {
    match self {
      Self::Input(InputSubmission::Unanswered { reason, detail, .. })
      | Self::Write(WriteSubmission::Unanswered { reason, detail }) => {
        Some((reason, detail.as_ref()))
      }
      Self::Input(_) | Self::Write(_) => None,
    }
  }

  #[must_use]
  pub fn is_settled(&self) -> bool {
    matches!(
      self.status(),
      SubmissionStatus::Done | SubmissionStatus::Unanswered
    )
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubmissionRecord {
  pub id: SubmissionId,
  pub conversation_id: ConversationId,
  pub request_id: Option<String>,
  pub state: SubmissionState,
}

impl SubmissionRecord {
  #[must_use]
  pub fn from_create(create: SubmissionCreate, id: SubmissionId) -> Self {
    Self {
      id,
      conversation_id: create.conversation_id,
      request_id: create.request_id,
      state: create.state,
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubmissionCreate {
  pub conversation_id: ConversationId,
  pub request_id: Option<String>,
  pub state: SubmissionState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum SubmissionSettlement {
  Done {
    answer: EntryId,
  },
  Unanswered {
    reason: String,
    #[serde(
      default,
      skip_serializing_if = "Option::is_none",
      deserialize_with = "present"
    )]
    detail: Option<JsonValue>,
  },
}

fn serialize_submission<S: Serializer>(
  serializer: S,
  name: &'static str,
  id: Option<SubmissionId>,
  conversation_id: ConversationId,
  request_id: Option<&str>,
  state: &SubmissionState,
) -> Result<S::Ok, S::Error> {
  let mut out = serializer.serialize_struct(name, 9)?;
  out.serialize_field("conversationId", &conversation_id)?;
  if let Some(request_id) = request_id {
    out.serialize_field("requestId", request_id)?;
  }
  out.serialize_field("type", &state.submission_type())?;
  out.serialize_field("status", &state.status())?;
  if let Some(entry) = state.entry() {
    out.serialize_field("entry", &entry)?;
  }
  if let Some((reason, detail)) = state.unanswered() {
    out.serialize_field("reason", reason)?;
    if let Some(detail) = detail {
      out.serialize_field("detail", detail)?;
    }
  }
  if let Some(id) = id {
    out.serialize_field("id", &id)?;
  }
  if let Some(answer) = state.answer() {
    out.serialize_field("answer", &answer)?;
  }
  out.end()
}

impl Serialize for SubmissionRecord {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serialize_submission(
      serializer,
      "SubmissionRecord",
      Some(self.id),
      self.conversation_id,
      self.request_id.as_deref(),
      &self.state,
    )
  }
}

impl Serialize for SubmissionCreate {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serialize_submission(
      serializer,
      "SubmissionCreate",
      None,
      self.conversation_id,
      self.request_id.as_deref(),
      &self.state,
    )
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmissionWire {
  #[serde(default)]
  id: Option<SubmissionId>,
  conversation_id: ConversationId,
  #[serde(default)]
  request_id: Option<String>,
  #[serde(rename = "type")]
  submission_type: SubmissionType,
  status: SubmissionStatus,
  #[serde(default)]
  entry: Option<EntryId>,
  #[serde(default)]
  answer: Option<EntryId>,
  #[serde(default)]
  reason: Option<String>,
  #[serde(default, deserialize_with = "present")]
  detail: Option<JsonValue>,
}

impl SubmissionWire {
  fn state<E: serde::de::Error>(self) -> Result<SubmissionState, E> {
    let Self {
      submission_type,
      status,
      entry,
      answer,
      reason,
      detail,
      ..
    } = self;
    let settled_fields = |member: &str| -> Result<(), E> {
      forbidden(reason.as_ref(), "reason", member)?;
      forbidden(detail.as_ref(), "detail", member)
    };
    let without_answer = |member: &str| -> Result<(), E> {
      forbidden(answer.as_ref(), "answer", member)?;
      settled_fields(member)
    };
    let queued = |member: &str| -> Result<(), E> {
      forbidden(entry.as_ref(), "entry", member)?;
      without_answer(member)
    };
    let single_entry = |member: &str| -> Result<EntryId, E> {
      without_answer(member)?;
      required(entry, "entry", member)
    };
    Ok(match (submission_type, status) {
      (SubmissionType::Input, SubmissionStatus::Queued) => {
        queued("a queued input submission")?;
        SubmissionState::Input(InputSubmission::Queued)
      }
      (SubmissionType::Input, SubmissionStatus::Placed) => {
        let entry = single_entry("a placed input submission")?;
        SubmissionState::Input(InputSubmission::Placed { entry })
      }
      (SubmissionType::Input, SubmissionStatus::Done) => {
        let member = "a done input submission";
        settled_fields(member)?;
        SubmissionState::Input(InputSubmission::Done {
          entry: required(entry, "entry", member)?,
          answer: required(answer, "answer", member)?,
        })
      }
      (SubmissionType::Input, SubmissionStatus::Unanswered) => {
        let member = "an unanswered input submission";
        forbidden(answer.as_ref(), "answer", member)?;
        SubmissionState::Input(InputSubmission::Unanswered {
          entry,
          reason: required(reason, "reason", member)?,
          detail,
        })
      }
      (SubmissionType::Write, SubmissionStatus::Queued) => {
        queued("a queued write submission")?;
        SubmissionState::Write(WriteSubmission::Queued)
      }
      (SubmissionType::Write, SubmissionStatus::Placed) => {
        return Err(E::custom("a write submission cannot be placed"));
      }
      (SubmissionType::Write, SubmissionStatus::Done) => {
        let entry = single_entry("a done write submission")?;
        SubmissionState::Write(WriteSubmission::Done { entry })
      }
      (SubmissionType::Write, SubmissionStatus::Unanswered) => {
        let member = "an unanswered write submission";
        forbidden(entry.as_ref(), "entry", member)?;
        forbidden(answer.as_ref(), "answer", member)?;
        SubmissionState::Write(WriteSubmission::Unanswered {
          reason: required(reason, "reason", member)?,
          detail,
        })
      }
    })
  }
}

impl<'de> Deserialize<'de> for SubmissionRecord {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let mut wire = SubmissionWire::deserialize(deserializer)?;
    let id = required(wire.id.take(), "id", "a submission record")?;
    let conversation_id = wire.conversation_id;
    let request_id = wire.request_id.take();
    Ok(Self {
      id,
      conversation_id,
      request_id,
      state: wire.state()?,
    })
  }
}

impl<'de> Deserialize<'de> for SubmissionCreate {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let mut wire = SubmissionWire::deserialize(deserializer)?;
    forbidden(wire.id.as_ref(), "id", "a submission create value")?;
    let conversation_id = wire.conversation_id;
    let request_id = wire.request_id.take();
    Ok(Self {
      conversation_id,
      request_id,
      state: wire.state()?,
    })
  }
}

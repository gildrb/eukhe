use std::fmt;
use std::marker::PhantomData;

use eukhe_chord::json::{from_json, to_json, JsonError, JsonValue};
use eukhe_types::input_origin::InputOrigin;
use serde::{Deserialize, Serialize};

use crate::harness::types::{CompactionReason, ToolDiagnostic};
use crate::types::{EntryData, EntryDraft, EntryRecord, NoData, TypedEntry, TypedEntryDraft};

pub struct Entry<D = NoData> {
  kind: &'static str,
  data: PhantomData<fn() -> D>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Entry kind must be a non-empty string")]
pub struct EntryKindError;

impl<D> Entry<D> {
  /// # Errors
  pub const fn define(kind: &'static str) -> Result<Self, EntryKindError> {
    if kind.is_empty() {
      return Err(EntryKindError);
    }
    Ok(Self {
      kind,
      data: PhantomData,
    })
  }

  const fn builtin(kind: &'static str) -> Self {
    Self {
      kind,
      data: PhantomData,
    }
  }

  #[must_use]
  pub const fn kind(&self) -> &'static str {
    self.kind
  }

  #[must_use]
  pub fn is(&self, entry: Option<&EntryRecord>) -> bool {
    entry.is_some_and(|entry| entry.kind == self.kind)
  }
}

impl<D: EntryData> Entry<D> {
  /// # Errors
  pub fn narrow(&self, entry: EntryRecord) -> Result<Option<TypedEntry<D>>, JsonError> {
    if entry.kind != self.kind {
      return Ok(None);
    }
    let data = D::decode(entry.data.as_ref())?;
    Ok(Some(TypedEntry::new(entry, data)))
  }

  /// # Errors
  pub fn draft(&self, draft: &TypedEntryDraft<D>) -> Result<EntryDraft, JsonError> {
    Ok(EntryDraft {
      kind: self.kind.to_owned(),
      model: draft.model.clone(),
      data: draft.data.encode()?,
      head: draft.head,
      edits: draft.edits.clone(),
    })
  }
}

/// # Errors
pub const fn define_entry<D>(kind: &'static str) -> Result<Entry<D>, EntryKindError> {
  Entry::define(kind)
}

impl<D> Clone for Entry<D> {
  fn clone(&self) -> Self {
    *self
  }
}

impl<D> Copy for Entry<D> {}

impl<D> fmt::Debug for Entry<D> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Entry").field("kind", &self.kind).finish()
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolResultData {
  pub diagnostics: Vec<ToolDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionData {
  pub reason: CompactionReason,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub summary: Option<CompactionSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionSummary {
  pub summary: String,
  pub read_files: Vec<String>,
  pub modified_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserData {
  pub origin: InputOrigin,
}

#[derive(Serialize, Deserialize)]
struct StoredUserData {
  origin: InputOrigin,
}

impl EntryData for UserData {
  fn decode(data: Option<&JsonValue>) -> Result<Self, JsonError> {
    Ok(Self {
      origin: match data {
        Some(data) => from_json::<StoredUserData>(data)?.origin,
        None => InputOrigin::User,
      },
    })
  }

  fn encode(&self) -> Result<Option<JsonValue>, JsonError> {
    match &self.origin {
      InputOrigin::User => Ok(None),
      InputOrigin::Goal { .. }
      | InputOrigin::Loop { .. }
      | InputOrigin::Autonomous { .. }
      | InputOrigin::Director
      | InputOrigin::QuotaResume
      | InputOrigin::CompactionResume
      | InputOrigin::RestartResume
      | InputOrigin::Report { .. } => to_json(&StoredUserData {
        origin: self.origin.clone(),
      })
      .map(Some),
    }
  }
}

pub static USER_ENTRY: Entry<UserData> = Entry::builtin("pi.user");

pub static ASSISTANT_ENTRY: Entry = Entry::builtin("pi.assistant");

pub static SYSTEM_ENTRY: Entry = Entry::builtin("pi.system");

pub static TOOL_RESULT_ENTRY: Entry<ToolResultData> = Entry::builtin("pi.tool-result");

pub static RESET_ENTRY: Entry = Entry::builtin("pi.reset");

pub static COMPACTION_ENTRY: Entry<CompactionData> = Entry::builtin("pi.compaction");

pub static DROP_ENTRY: Entry = Entry::builtin("pi.drop");

#[cfg(test)]
mod tests {

  use eukhe_chord::json::{to_json, JsonValue};
  use serde::{Deserialize, Serialize};

  use super::*;
  use crate::harness::types::ToolDiagnosticSeverity;
  use crate::types::{ConversationId, EntryHead, EntryId};

  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  struct Note {
    text: String,
  }

  static NOTE: Entry<Note> = match define_entry("t.note") {
    Ok(token) => token,
    Err(_) => panic!("invalid entry kind"),
  };
  static MARKER: Entry = match Entry::define("t.marker") {
    Ok(token) => token,
    Err(_) => panic!("invalid entry kind"),
  };

  fn record(kind: &str, data: Option<JsonValue>) -> EntryRecord {
    EntryRecord {
      model: None,
      data,
      edits: None,
      kind: kind.to_owned(),
      id: EntryId::from_number(3),
      conversation_id: ConversationId::from_number(1),
      head: None,
      by_task_id: None,
    }
  }

  #[test]
  fn rejects_empty_entry_kinds() {
    assert_eq!(
      define_entry::<NoData>("").unwrap_err().to_string(),
      "Entry kind must be a non-empty string"
    );
  }

  #[test]
  fn types_typed_entries() {
    let note = NOTE
      .narrow(record(
        "t.note",
        Some(JsonValue::parse(r#"{"text":"x"}"#).unwrap()),
      ))
      .unwrap()
      .unwrap();
    assert_eq!(note.data().text, "x");
    assert_eq!(note.kind, "t.note");
    assert!(NOTE.narrow(record("t.marker", None)).unwrap().is_none());
    assert!(NOTE.narrow(record("t.note", None)).is_err());
    let marker = MARKER.narrow(record("t.marker", None)).unwrap().unwrap();
    assert_eq!(*marker.data(), NoData);

    assert!(NOTE.is(Some(&record("t.note", None))));
    assert!(!NOTE.is(Some(&record("t.raw", None))));
    assert!(!NOTE.is(None));

    let draft = NOTE
      .draft(&TypedEntryDraft {
        model: None,
        data: Note {
          text: "x".to_owned(),
        },
        head: None,
        edits: None,
      })
      .unwrap();
    assert_eq!(
      to_json(&draft).unwrap().to_string(),
      r#"{"kind":"t.note","data":{"text":"x"}}"#
    );
    let draft = MARKER
      .draft(&TypedEntryDraft {
        head: Some(EntryHead::SelfEntry),
        ..TypedEntryDraft::default()
      })
      .unwrap();
    assert_eq!(
      to_json(&draft).unwrap().to_string(),
      r#"{"kind":"t.marker","head":"self"}"#
    );
  }

  #[test]
  fn defines_built_in_entries() {
    let kinds = [
      USER_ENTRY.kind(),
      ASSISTANT_ENTRY.kind(),
      SYSTEM_ENTRY.kind(),
      TOOL_RESULT_ENTRY.kind(),
      RESET_ENTRY.kind(),
      COMPACTION_ENTRY.kind(),
      DROP_ENTRY.kind(),
    ];
    assert_eq!(
      kinds,
      [
        "pi.user",
        "pi.assistant",
        "pi.system",
        "pi.tool-result",
        "pi.reset",
        "pi.compaction",
        "pi.drop"
      ]
    );
    let data = r#"{"diagnostics":[{"severity":"warn","code":"truncated","message":"truncated"},{"severity":"info","message":"ok"}]}"#;
    let result = TOOL_RESULT_ENTRY
      .narrow(record(
        "pi.tool-result",
        Some(JsonValue::parse(data).unwrap()),
      ))
      .unwrap()
      .unwrap();
    assert_eq!(
      result.data().diagnostics[0].severity,
      ToolDiagnosticSeverity::Warn
    );
    assert_eq!(to_json(result.data()).unwrap().to_string(), data);
    let compaction = COMPACTION_ENTRY.narrow(record(
      "pi.compaction",
      Some(JsonValue::parse(r#"{"reason":"overflow"}"#).unwrap()),
    ));
    assert_eq!(
      compaction.unwrap().unwrap().data().reason,
      CompactionReason::Overflow
    );
  }
}

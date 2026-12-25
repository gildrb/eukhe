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
      origin: if let Some(data) = data {
        from_json::<StoredUserData>(data)?.origin
      } else {
        InputOrigin::User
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
#[path = "entries_tests.rs"]
mod tests;

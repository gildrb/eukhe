use crate::storage::{v1_doc, Checkpoint};
use eukhe_chord::delta::Draft;
use eukhe_chord::json::{to_json, JsonValue};
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{EntryId, LatestFork};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallState {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thread: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub run_key: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub head: Option<EntryId>,
  pub pieces: Vec<String>,
  pub through: u64,
  pub timestamp: u64,
}

pub static CALL_DOC: ConversationDoc<CallState> = v1_doc(
  "eukhe.optchat.call",
  LatestFork::Initial,
  Checkpoint::Default,
);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoggedState {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thread: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub through: Option<EntryId>,
  pub lines: u64,
}

pub static LOGGED_DOC: ConversationDoc<LoggedState> = v1_doc(
  "eukhe.optchat.logged",
  LatestFork::Current,
  Checkpoint::Default,
);

pub(crate) fn write<T: Serialize>(
  draft: &Draft,
  value: &T,
  optional: &[&str],
) -> SessionResult<()> {
  let JsonValue::Object(fields) = to_json(value)? else {
    return Err(eukhe_durable::session::SessionError::type_error(
      "an eukhe.optchat document must be an object",
    ));
  };
  for key in optional {
    if fields.get(key).is_none() {
      draft.delete(*key)?;
    }
  }
  for (key, field) in fields.iter() {
    draft.set(key.as_ref(), field.clone())?;
  }
  Ok(())
}

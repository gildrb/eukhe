use eukhe_chord::json::JsonValue;
use serde::{Deserialize, Serialize};

use super::types::{CodemodeDeclaredGlobal, CodemodeOutcome};
use crate::documents::{DocDefinition, RewindableConversationDoc, TaskDoc};
use crate::harness::types::ToolExecutionResult;
use crate::types::RewindableFork;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartTool {
  pub name: String,
  pub js_name: String,
  pub description: String,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub structured: bool,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartNamespace {
  pub name: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub description: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub instructions: Option<String>,
  pub tools: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodemodeStart {
  pub version: u32,
  pub started_at: f64,
  pub seed: u32,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub fingerprint: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub deadline: Option<f64>,
  pub tools: Vec<StartTool>,
  pub namespaces: Vec<StartNamespace>,
  pub globals: Vec<CodemodeDeclaredGlobal>,
  pub max_output_tokens: u64,
  pub store: JsonValue,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodemodeRunState {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub start: Option<CodemodeStart>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub output_dir: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub result: Option<ToolExecutionResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalGlobal {
  pub name: String,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "crate::types::json_serde::present"
  )]
  pub args: Option<JsonValue>,
  pub outcome: CodemodeOutcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
  pub id: u64,
  pub at: f64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub issued_after: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub global: Option<JournalGlobal>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodemodeJournal {
  pub entries: Vec<JournalEntry>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub first_issued: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodemodeStore {
  pub values: JsonValue,
}

impl Default for CodemodeStore {
  fn default() -> Self {
    Self {
      values: JsonValue::object(),
    }
  }
}

/// `pi.codemode.run` of a code mode call's task; gone when it settles.
pub static CODEMODE_RUN_DOC: TaskDoc<CodemodeRunState> = if let Ok(token) =
  TaskDoc::define(DocDefinition {
    kind: "pi.codemode.run",
    version: 1,
    initial: CodemodeRunState::default,
    migrate: None,
    checkpoint_when: None,
  }) {
  token
} else {
  panic!("invalid pi.codemode.run definition")
};

/// `pi.codemode.journal` of a code mode call's task; gone when it settles.
pub static CODEMODE_JOURNAL_DOC: TaskDoc<CodemodeJournal> = if let Ok(token) =
  TaskDoc::define(DocDefinition {
    kind: "pi.codemode.journal",
    version: 1,
    initial: CodemodeJournal::default,
    migrate: None,
    checkpoint_when: None,
  }) {
  token
} else {
  panic!("invalid pi.codemode.journal definition")
};

/// `pi.codemode.store` of a conversation: rewindable and copied as of the
/// fork point, so a fork sees the values as they were when its entry was
/// committed.
pub static CODEMODE_STORE_DOC: RewindableConversationDoc<CodemodeStore> = if let Ok(token) =
  RewindableConversationDoc::define(
    DocDefinition {
      kind: "pi.codemode.store",
      version: 1,
      initial: CodemodeStore::default,
      migrate: None,
      checkpoint_when: None,
    },
    RewindableFork::AsOf,
  ) {
  token
} else {
  panic!("invalid pi.codemode.store definition")
};

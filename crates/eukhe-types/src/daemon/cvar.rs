use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CvarValue {
  pub id: String,
  pub value: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CvarReply {
  pub values: Vec<CvarValue>,
  #[serde(default)]
  pub errors: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CvarFailureKind {
  Global,
  Undeclared,
  BadValue,
  NotBool,
  Cycle,
  UnknownAlias,
  Parse,
  Action,
  Document,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CvarFailureData {
  pub kind: CvarFailureKind,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub id: Option<String>,
  pub message: String,
}

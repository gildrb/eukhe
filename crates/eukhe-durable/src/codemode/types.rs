use std::sync::Arc;

use eukhe_chord::json::{JsonObject, JsonValue};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextOrigin {
  Script,
  Console,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CodemodeOutputItem {
  Text { text: String, origin: TextOrigin },
  Image { data: String, mime_type: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodemodeErrorKind {
  Script,
  Timeout,
  Aborted,
  Sandbox,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodemodeError {
  pub kind: CodemodeErrorKind,
  pub name: Option<String>,
  pub message: String,
  pub stack: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CodemodeStoreWrites {
  pub set: IndexMap<String, JsonValue>,
  pub delete: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodemodeDuring {
  pub seq: u64,
  pub issued: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CodemodeEnding {
  Completed {
    value: Option<JsonValue>,
    store_writes: CodemodeStoreWrites,
  },
  Failed(CodemodeError),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodemodeResult {
  pub ending: CodemodeEnding,
  pub output: Vec<CodemodeOutputItem>,
  pub during: Option<CodemodeDuring>,
}

impl CodemodeResult {
  #[must_use]
  pub fn is_ok(&self) -> bool {
    matches!(self.ending, CodemodeEnding::Completed { .. })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CodemodeCallTarget {
  Tool,
  Global,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodemodeHostCall {
  pub id: u64,
  pub target: CodemodeCallTarget,
  pub name: String,
  pub args: Option<JsonValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "OutcomeRepr", into = "OutcomeRepr")]
pub enum CodemodeOutcome {
  Ok {
    value: Option<JsonValue>,
  },
  Err {
    message: String,
    properties: Option<JsonObject>,
  },
}

#[derive(Serialize, Deserialize)]
struct OutcomeRepr {
  ok: bool,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "crate::types::json_serde::present"
  )]
  value: Option<JsonValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  message: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  properties: Option<JsonValue>,
}

#[derive(Debug, thiserror::Error)]
enum OutcomeReprError {
  #[error("a failed outcome has no message")]
  NoMessage,
  #[error("the properties of a failed outcome are not an object")]
  PropertiesNotAnObject,
}

impl TryFrom<OutcomeRepr> for CodemodeOutcome {
  type Error = OutcomeReprError;

  fn try_from(repr: OutcomeRepr) -> Result<Self, Self::Error> {
    if repr.ok {
      return Ok(Self::Ok { value: repr.value });
    }
    let Some(message) = repr.message else {
      return Err(::core::convert::Into::into(OutcomeReprError::NoMessage));
    };
    let properties = repr.properties.map_or(Ok(None), |value| {
      if let JsonValue::Object(object) = value {
        Ok(Some(JsonObject::clone(&object)))
      } else {
        Err(OutcomeReprError::PropertiesNotAnObject)
      }
    })?;
    Ok(Self::Err {
      message,
      properties,
    })
  }
}

impl From<CodemodeOutcome> for OutcomeRepr {
  fn from(outcome: CodemodeOutcome) -> Self {
    match outcome {
      CodemodeOutcome::Ok { value } => Self {
        ok: true,
        value,
        message: None,
        properties: None,
      },
      CodemodeOutcome::Err {
        message,
        properties,
      } => Self {
        ok: false,
        value: None,
        message: Some(message),
        properties: properties.map(|object| JsonValue::Object(Arc::new(object))),
      },
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodemodeDeclaredTool {
  pub name: String,
  pub js_name: String,
  pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodemodeDeclaredGlobal {
  pub name: String,
  pub spread: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CodemodeCallStatus {
  Running,
  Ok,
  Error,
  Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodemodeNestedCall {
  pub id: u64,
  pub name: String,
  pub args: String,
  pub status: CodemodeCallStatus,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub duration_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodemodeToolDetails {
  pub calls: Vec<CodemodeNestedCall>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub full_output_path: Option<String>,
}

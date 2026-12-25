use std::sync::Arc;

use indexmap::IndexMap;
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};

use super::string_enum::string_enum;
use super::usage::Usage;
use super::{ClassifierApi, ImageContent, JsonObject, ProviderId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassifierBoolCriteria {
  #[serde(rename = "true")]
  pub when_true: String,
  #[serde(rename = "false")]
  pub when_false: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ClassifierQuestion {
  #[serde(rename = "choice")]
  Choice {
    instructions: String,
    criteria: IndexMap<String, String>,
  },
  #[serde(rename = "score")]
  Score {
    instructions: String,
    criteria: Vec<String>,
  },
  #[serde(rename = "bool")]
  Bool {
    instructions: String,
    criteria: ClassifierBoolCriteria,
  },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassifierContext {
  pub state: JsonObject,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub images: Option<Vec<ImageContent>>,
  pub questions: IndexMap<String, ClassifierQuestion>,
}

fn serialize_probabilities<S: Serializer>(
  probabilities: &IndexMap<String, f64>,
  serializer: S,
) -> Result<S::Ok, S::Error> {
  struct JsNumber(f64);
  impl Serialize for JsNumber {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
      super::js_number::serialize(&self.0, serializer)
    }
  }
  let mut map = serializer.serialize_map(Some(probabilities.len()))?;
  for (key, value) in probabilities {
    map.serialize_entry(key, &JsNumber(*value))?;
  }
  map.end()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ClassifierAnswer {
  #[serde(rename = "choice")]
  Choice {
    choice: String,
    #[serde(serialize_with = "serialize_probabilities")]
    probabilities: IndexMap<String, f64>,
    #[serde(serialize_with = "super::js_number::serialize")]
    confidence: f64,
  },
  #[serde(rename = "score")]
  Score {
    #[serde(serialize_with = "super::js_number::serialize")]
    score: f64,
    #[serde(serialize_with = "super::js_number::serialize")]
    confidence: f64,
  },
  #[serde(rename = "bool")]
  Bool {
    #[serde(serialize_with = "super::js_number::serialize")]
    probability: f64,
  },
}

string_enum! {
    pub enum ClassifierStopReason {
        Stop => "stop",
        Error => "error",
        Aborted => "aborted",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifierResult {
  pub api: ClassifierApi,
  pub provider: ProviderId,
  pub model: Arc<str>,
  pub answers: IndexMap<String, ClassifierAnswer>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Usage>,
  pub stop_reason: ClassifierStopReason,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error_message: Option<String>,
  pub timestamp: u64,
}

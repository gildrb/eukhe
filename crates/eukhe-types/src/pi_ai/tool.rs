use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::string_enum::string_enum;
use super::ToolSchema;

string_enum! {
    pub enum GrammarFormat {
        OpenAILark => "openai_lark",
        OpenAIRegex => "openai_regex",
    }
}

pub type GrammarVariants = IndexMap<GrammarFormat, String>;

string_enum! {
    pub enum JsonSchemaStrictness {
        Prefer => "prefer",
        Require => "require",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ConstrainedSamplingConfig {
  #[serde(rename = "json_schema")]
  JsonSchema { strict: JsonSchemaStrictness },
  #[serde(rename = "grammar")]
  Grammar { variants: GrammarVariants },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolConstrainedSampling {
  Disabled,
  Config(ConstrainedSamplingConfig),
}

impl Serialize for ToolConstrainedSampling {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match self {
      Self::Disabled => serializer.serialize_bool(false),
      Self::Config(config) => config.serialize(serializer),
    }
  }
}

impl<'de> Deserialize<'de> for ToolConstrainedSampling {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Wire {
      Flag(bool),
      Config(ConstrainedSamplingConfig),
    }
    match Wire::deserialize(deserializer)? {
      Wire::Flag(false) => Ok(Self::Disabled),
      Wire::Flag(true) => Err(D::Error::custom(
        "constrainedSampling must be false or a constrained sampling config",
      )),
      Wire::Config(config) => Ok(Self::Config(config)),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
  pub name: String,
  pub description: String,
  pub parameters: ToolSchema,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub constrained_sampling: Option<ToolConstrainedSampling>,
  #[serde(default, skip_serializing_if = "is_zero")]
  pub priority: u32,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // Serde passes a reference.
const fn is_zero(priority: &u32) -> bool {
  *priority == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolReference {
  pub name: String,
}

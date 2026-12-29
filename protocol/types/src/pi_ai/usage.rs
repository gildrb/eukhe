use serde::{Deserialize, Serialize};

use super::string_enum::string_enum;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageCost {
  #[serde(serialize_with = "super::js_number::serialize")]
  pub input: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub output: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub cache_read: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub cache_write: f64,
  #[serde(serialize_with = "super::js_number::serialize")]
  pub total: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
  pub input: u64,
  pub output: u64,
  pub cache_read: u64,
  pub cache_write: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cache_write_1h: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reasoning: Option<u64>,
  pub total_tokens: u64,
  pub cost: UsageCost,
}

impl Usage {
  #[must_use]
  pub const fn prompt_tokens(&self) -> u64 {
    self
      .input
      .saturating_add(self.cache_read)
      .saturating_add(self.cache_write)
  }

  #[must_use]
  pub const fn component_tokens(&self) -> u64 {
    self.prompt_tokens().saturating_add(self.output)
  }
}

string_enum! {
    pub enum StopReason {
        Pending => "pending",
        Stop => "stop",
        Length => "length",
        ToolUse => "toolUse",
        Error => "error",
        Aborted => "aborted",
        Deferred => "deferred",
    }
}

string_enum! {
    pub enum DoneReason {
        Stop => "stop",
        Length => "length",
        ToolUse => "toolUse",
        Deferred => "deferred",
    }
}

string_enum! {
    pub enum ErrorReason {
        Aborted => "aborted",
        Error => "error",
    }
}

impl From<DoneReason> for StopReason {
  fn from(reason: DoneReason) -> Self {
    Self::parse(reason.as_str()).expect("DoneReason is a StopReason wire word")
  }
}

impl From<ErrorReason> for StopReason {
  fn from(reason: ErrorReason) -> Self {
    Self::parse(reason.as_str()).expect("ErrorReason is a StopReason wire word")
  }
}

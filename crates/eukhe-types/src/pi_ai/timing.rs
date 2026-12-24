use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseTiming {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub first_byte_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub first_token_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_token_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptProgress {
  pub total: u64,
  pub cache: u64,
  pub processed: u64,
  pub time_ms: u64,
}

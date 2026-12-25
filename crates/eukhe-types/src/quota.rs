use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
  pub label: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub window_minutes: Option<u64>,
  pub used_permille: u32,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub resets_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaSource {
  Headers,
  StreamFrame,
  UsageEndpoint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanQuota {
  pub provider: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub plan: Option<String>,
  pub windows: Vec<QuotaWindow>,
  pub read_at_ms: u64,
  pub source: QuotaSource,
}

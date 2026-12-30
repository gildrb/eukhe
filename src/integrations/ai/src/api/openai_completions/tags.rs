use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub(crate) enum ReasoningDetailType {
  #[serde(rename = "reasoning.summary")]
  Summary,
  #[serde(rename = "reasoning.encrypted")]
  Encrypted,
  #[serde(rename = "reasoning.text")]
  Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PartType {
  Text,
}

use serde::{Deserialize, Serialize};

pub const CHAT_VIEW_CAPABILITY: &str = "chat_view";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatViewReply {
  #[serde(default)]
  pub view: Option<ChatViewSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatViewSnapshot {
  pub text: String,
  pub messages: u64,
  pub lines: u64,
  pub bytes: u64,
}

#[cfg(test)]
#[path = "chat_view_tests.rs"]
mod tests;

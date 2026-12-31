use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::message::Message;
use super::tool::Tool;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Context {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub system_prompt: Option<String>,
  pub messages: Vec<Message>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tools: Option<Vec<Tool>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranscriptContext {
  messages: Arc<[Message]>,
}

impl TranscriptContext {
  #[doc(hidden)]
  #[must_use]
  pub fn from_normalized_messages(messages: Vec<Message>) -> Self {
    Self {
      messages: messages.into(),
    }
  }

  #[must_use]
  pub fn messages(&self) -> &[Message] {
    &self.messages
  }

  #[must_use]
  pub fn into_messages(self) -> Vec<Message> {
    self.messages.to_vec()
  }
}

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
mod tests {
  use super::*;

  #[test]
  fn chat_view_reply_roundtrip() {
    crate::daemon::rt::<ChatViewReply>(
      r#"{"view":{"text":"<chat>\n0+1|hello\n</chat>","messages":1,"lines":1,"bytes":25}}"#,
    );
    crate::daemon::rt::<ChatViewReply>(r#"{"view":null}"#);
  }

  #[test]
  fn a_reply_without_a_view_reads_as_none() {
    let reply: ChatViewReply = serde_json::from_str("{}").expect("decodes");
    assert_eq!(reply, ChatViewReply { view: None });
  }
}

use serde::{Deserialize, Serialize};

/// The server capability that advertises the `get_chat_view` command.
pub const CHAT_VIEW_CAPABILITY: &str = "chat_view";

/// The `get_chat_view` response data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatViewReply {
  /// `None` when the session keeps no chat memory: a subagent (its view
  /// rides its own first message) or the faux verification harness; or
  /// when nothing is pinned: a fresh conversation, or one whose
  /// transcript still holds every message (the agent sees no view).
  #[serde(default)]
  pub view: Option<ChatViewSnapshot>,
}

/// The chat view at the moment of the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatViewSnapshot {
  /// The agent's rendering: `<chat>`, one `id+n|text` line per part,
  /// `</chat>`.
  pub text: String,
  /// Messages the view covers.
  pub messages: u64,
  /// View lines (one per part).
  pub lines: u64,
  /// The rendered text's size in bytes.
  pub bytes: u64,
}

#[cfg(test)]
#[path = "chat_view_tests.rs"]
mod tests;

use serde::{Deserialize, Serialize};

/// The server capability that advertises `get_memory` and the
/// `memory_update` session event.
pub const MEMORY_CAPABILITY: &str = "memory";

/// The server capability that advertises `get_memory_tree`.
pub const MEMORY_TREE_CAPABILITY: &str = "memory_tree";

/// The view's sawtooth ceiling, in UTF-8 bytes of line text: once the view
/// passes it, one batch merges it down to [`MEMORY_VIEW_FLOOR`].
pub const MEMORY_VIEW_CEILING: u64 = 128_000;

/// The size a batch merges the view down to, in UTF-8 bytes.
pub const MEMORY_VIEW_FLOOR: u64 = 64_000;

/// One tree node as the view shows it: `id+n|text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryLine {
  /// The first message the node covers.
  pub id: u64,
  /// How many messages it covers (a power of two).
  pub count: u64,
  /// Its summary, newlines kept.
  pub text: String,
}

/// What the compactor or the view just did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum MemoryUpdate {
  /// Nodes were built (by the model, or free: a short message or two
  /// short lines), in the order they were built.
  Summarized {
    lines: Vec<MemoryLine>,
    /// The view's size after them, in bytes of line text.
    view_bytes: u64,
  },
  /// One batch merged the view down (§3.2's sawtooth).
  Merged {
    pairs: u64,
    before_bytes: u64,
    after_bytes: u64,
  },
  /// A request read the view: the memory entered a model call.
  Retrieved {
    /// Messages the view covered.
    messages: u64,
    /// The view's size, in bytes of line text.
    view_bytes: u64,
  },
  /// The compactor has no work left: every node built, every held merge
  /// run, nothing waiting. Published once per quiet stretch, so a client
  /// clears a working marker without a clock.
  Quiesced,
}

/// The chat memory's state for the `/memory` header and the status gauge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryStatusSnapshot {
  /// Messages in the chat (`T`).
  pub messages: u64,
  /// View lines.
  pub lines: u64,
  /// The view's size, in bytes of line text.
  pub view_bytes: u64,
  /// Messages whose view line is not summarized yet.
  pub unsummarized: u64,
  /// Compactor calls running or waiting out their retry delay.
  pub running: u64,
  /// The compactor model as configured (`provider/model-id`); `None`
  /// when it follows the default model.
  #[serde(default)]
  pub model: Option<String>,
  /// The newest compactor failure not resolved yet.
  #[serde(default)]
  pub last_error: Option<String>,
}

/// `zoom(id, n)` as `/memory zoom <id> <n>` asks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryZoom {
  pub id: u64,
  pub count: u64,
}

/// The `get_memory` response data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryReply {
  /// `None` when the session keeps no chat memory.
  #[serde(default)]
  pub memory: Option<MemorySnapshot>,
}

/// The chat memory at the moment of the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySnapshot {
  pub status: MemoryStatusSnapshot,
  /// Without a zoom: the view as the model sees it, one `id+n|text` line
  /// per node, oldest first, without the `<chat>` frame. With one: the
  /// zoom tool's answer, verbatim.
  pub text: String,
}

/// The `get_memory_tree` response data: one level of the memory tree, for
/// the `/memory` tree and the dashboard's Memory view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTreeReply {
  /// `None` when the session keeps no chat memory.
  #[serde(default)]
  pub tree: Option<MemoryTree>,
}

/// One level of the memory tree at the moment of the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTree {
  pub status: MemoryStatusSnapshot,
  /// The line this level opens; `None` for the view (the top level, the
  /// lines the agent sees).
  #[serde(default)]
  pub node: Option<MemoryZoom>,
  pub level: MemoryTreeLevel,
}

/// What a line opens into: the view's lines, the two lines under a line
/// (`zoom(id, n)`), or, under a one-message line, the message whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum MemoryTreeLevel {
  /// Summary lines, oldest first.
  Lines { nodes: Vec<MemoryTreeNode> },
  /// The one message under a `id+1` line.
  Message { message: MemoryTreeMessage },
  /// The request names no line (`n` not a power of two, `id` not a
  /// multiple of `n`, or past the chat's end).
  NoLine,
}

/// One tree node (`id+n`) with what a reader needs to pick it: its time
/// span, the kinds of messages under it, and its summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTreeNode {
  /// The first message the node covers.
  pub id: u64,
  /// How many messages it covers (a power of two).
  pub count: u64,
  /// The date (`date(id)`, RFC 3339 with the local offset) of its first
  /// message.
  pub first_date: String,
  /// The date of its last message.
  pub last_date: String,
  /// The kinds of its messages with their counts, most frequent first
  /// (ties by kind name).
  pub kinds: Vec<MemoryKindCount>,
  /// Its summary, newlines kept; `None` while it is not summarized yet.
  #[serde(default)]
  pub summary: Option<String>,
}

/// How many messages of one kind (`user`, `talk`, `tool`, `echo`, `work`,
/// ...) a node covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryKindCount {
  pub kind: String,
  pub count: u64,
}

/// One logged message, whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTreeMessage {
  pub id: u64,
  pub kind: String,
  /// RFC 3339 with the local offset.
  pub date: String,
  pub text: String,
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;

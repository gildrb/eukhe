use serde::{Deserialize, Serialize};

pub const MEMORY_CAPABILITY: &str = "memory";

pub const MEMORY_TREE_CAPABILITY: &str = "memory_tree";

pub const MEMORY_VIEW_CEILING: u64 = 128_000;

pub const MEMORY_VIEW_FLOOR: u64 = 64_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryLine {
  pub id: u64,
  pub count: u64,
  pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum MemoryUpdate {
  Summarized {
    lines: Vec<MemoryLine>,
    view_bytes: u64,
  },
  Merged {
    pairs: u64,
    before_bytes: u64,
    after_bytes: u64,
  },
  Retrieved {
    messages: u64,
    view_bytes: u64,
  },
  Quiesced,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryStatusSnapshot {
  pub messages: u64,
  pub lines: u64,
  pub view_bytes: u64,
  pub unsummarized: u64,
  pub running: u64,
  #[serde(default)]
  pub model: Option<String>,
  #[serde(default)]
  pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryZoom {
  pub id: u64,
  pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryReply {
  #[serde(default)]
  pub memory: Option<MemorySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySnapshot {
  pub status: MemoryStatusSnapshot,
  pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTreeReply {
  #[serde(default)]
  pub tree: Option<MemoryTree>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTree {
  pub status: MemoryStatusSnapshot,
  #[serde(default)]
  pub node: Option<MemoryZoom>,
  pub level: MemoryTreeLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum MemoryTreeLevel {
  Lines { nodes: Vec<MemoryTreeNode> },
  Message { message: MemoryTreeMessage },
  NoLine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTreeNode {
  pub id: u64,
  pub count: u64,
  pub first_date: String,
  pub last_date: String,
  pub kinds: Vec<MemoryKindCount>,
  #[serde(default)]
  pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryKindCount {
  pub kind: String,
  pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTreeMessage {
  pub id: u64,
  pub kind: String,
  pub date: String,
  pub text: String,
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;

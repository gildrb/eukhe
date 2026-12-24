use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const STATE_TREE_CAPABILITY: &str = "state_tree";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateTreeKind {
  Conversation,
  Entry,
  Task,
  Submission,
  Document,
}

impl StateTreeKind {
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Conversation => "conversation",
      Self::Entry => "entry",
      Self::Task => "task",
      Self::Submission => "submission",
      Self::Document => "document",
    }
  }
}

impl std::fmt::Display for StateTreeKind {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.write_str(self.name())
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateTreeNode {
  pub id: u64,
  pub parent: u64,
  pub kind: StateTreeKind,
  pub key: String,
  pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum StateTreeOp {
  Put(StateTreeNode),
  Del { id: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "record", content = "body", rename_all = "snake_case")]
pub enum StateTreeRecord {
  Do(StateTreeOp),
  Rewind(Vec<StateTreeOp>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateTreeSnapshot {
  pub cursor: u64,
  #[serde(default)]
  pub seq: Option<u64>,
  pub nodes: Vec<StateTreeNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateTreeRecords {
  pub from: u64,
  pub cursor: u64,
  pub records: Vec<StateTreeRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum StateTreeReply {
  Snapshot(StateTreeSnapshot),
  Records(StateTreeRecords),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateTreeNodeRef {
  pub id: u64,
  pub kind: StateTreeKind,
  pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum StateTreeEffect {
  Start(StateTreeNodeRef),
  Stop(StateTreeNodeRef),
  Restore(StateTreeNodeRef),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateRewindPlanReply {
  pub cursor: u64,
  pub target: u64,
  pub effects: Vec<StateTreeEffect>,
}

#[cfg(test)]
mod tests {
  use super::super::rt;

  #[test]
  fn state_tree_replies_roundtrip() {
    rt::<super::StateTreeReply>(
      r#"{"mode":"snapshot","cursor":2,"seq":5,"nodes":[{"id":1,"parent":0,"kind":"conversation","key":"1","value":{"id":1}}]}"#,
    );
    rt::<super::StateTreeReply>(
      r#"{"mode":"records","from":1,"cursor":3,"records":[{"record":"do","body":{"op":"put","id":2,"parent":1,"kind":"entry","key":"3","value":{"kind":"pi.user"}}},{"record":"do","body":{"op":"del","id":2}}]}"#,
    );
    rt::<super::super::DaemonOutbound>(
      r#"{"type":"state_tree_update","activeSessionId":"s1","update":{"from":3,"cursor":4,"records":[{"record":"do","body":{"op":"del","id":2}}]}}"#,
    );
    rt::<super::StateRewindPlanReply>(
      r#"{"cursor":3,"target":1,"effects":[{"effect":"stop","id":2,"kind":"task","key":"4"},{"effect":"restore","id":1,"kind":"document","key":"6"}]}"#,
    );
  }
}

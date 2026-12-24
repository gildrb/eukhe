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
mod tests {
  use super::*;

  #[test]
  fn memory_update_event_roundtrip() {
    crate::daemon::rt::<crate::daemon::SessionEvent>(
      r#"{"type":"memory_update","update":{"kind":"summarized","lines":[{"id":41,"count":1,"text":"user: hi"}],"viewBytes":87200}}"#,
    );
    crate::daemon::rt::<crate::daemon::SessionEvent>(
      r#"{"type":"memory_update","update":{"kind":"merged","pairs":37,"beforeBytes":128400,"afterBytes":63900}}"#,
    );
  }

  #[test]
  fn memory_reply_roundtrip() {
    crate::daemon::rt::<MemoryReply>(
      r#"{"memory":{"status":{"messages":2,"lines":2,"viewBytes":20,"unsummarized":0,"running":0,"model":"anthropic/claude-haiku-4-5","lastError":null},"text":"0+1|user: hi\n1+1|talk: hello"}}"#,
    );
    crate::daemon::rt::<MemoryReply>(r#"{"memory":null}"#);
  }

  #[test]
  fn memory_tree_reply_wire_structure() {
    let status = MemoryStatusSnapshot {
      messages: 3,
      lines: 2,
      view_bytes: 30,
      unsummarized: 1,
      running: 0,
      model: None,
      last_error: None,
    };
    let view = MemoryTreeReply {
      tree: Some(MemoryTree {
        status,
        node: None,
        level: MemoryTreeLevel::Lines {
          nodes: vec![
            MemoryTreeNode {
              id: 0,
              count: 2,
              first_date: "2026-10-01T09:00:00.000+02:00".to_string(),
              last_date: "2026-10-02T10:00:00.000+02:00".to_string(),
              kinds: vec![
                MemoryKindCount {
                  kind: "talk".to_string(),
                  count: 1,
                },
                MemoryKindCount {
                  kind: "user".to_string(),
                  count: 1,
                },
              ],
              summary: Some("user: hi\ntalk: hello".to_string()),
            },
            MemoryTreeNode {
              id: 2,
              count: 1,
              first_date: "2026-10-03T08:00:00.000+02:00".to_string(),
              last_date: "2026-10-03T08:00:00.000+02:00".to_string(),
              kinds: vec![MemoryKindCount {
                kind: "user".to_string(),
                count: 1,
              }],
              summary: None,
            },
          ],
        },
      }),
    };
    assert_eq!(
      serde_json::to_value(&view).unwrap(),
      serde_json::json!({ "tree": {
                "status": { "messages": 3, "lines": 2, "viewBytes": 30, "unsummarized": 1, "running": 0, "model": null, "lastError": null },
                "node": null,
                "level": { "kind": "lines", "nodes": [
                    { "id": 0, "count": 2, "firstDate": "2026-10-01T09:00:00.000+02:00", "lastDate": "2026-10-02T10:00:00.000+02:00",
                      "kinds": [{ "kind": "talk", "count": 1 }, { "kind": "user", "count": 1 }], "summary": "user: hi\ntalk: hello" },
                    { "id": 2, "count": 1, "firstDate": "2026-10-03T08:00:00.000+02:00", "lastDate": "2026-10-03T08:00:00.000+02:00",
                      "kinds": [{ "kind": "user", "count": 1 }], "summary": null },
                ] },
            } })
    );
    crate::daemon::rt::<MemoryTreeReply>(
      r#"{"tree":{"status":{"messages":3,"lines":2,"viewBytes":30,"unsummarized":1,"running":0,"model":null,"lastError":null},"node":{"id":2,"count":1},"level":{"kind":"message","message":{"id":2,"kind":"user","date":"2026-10-03T08:00:00.000+02:00","text":"what now?"}}}}"#,
    );
    crate::daemon::rt::<MemoryTreeReply>(
      r#"{"tree":{"status":{"messages":3,"lines":2,"viewBytes":30,"unsummarized":1,"running":0,"model":null,"lastError":null},"node":{"id":1,"count":2},"level":{"kind":"no_line"}}}"#,
    );
    crate::daemon::rt::<MemoryTreeReply>(r#"{"tree":null}"#);
  }
}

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

/// The tree reply's exact wire shape: the view level, an opened line,
/// a message leaf, a bad request, and a session without memory.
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

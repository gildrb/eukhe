use eukhe_types::daemon::{DaemonResumeCursor, MemoryZoom, SessionEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub(crate) const PROTOCOL_VERSION: u32 = 3;

pub(crate) const OPS: [&str; 10] = [
  "sessions", "open", "new", "prompt", "abort", "memory", "run", "export", "delete", "rename",
];

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum Pairing {
  Pair { token: String },
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct ClientFrame {
  pub(crate) id: u64,
  #[serde(flatten)]
  pub(crate) request: Request,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub(crate) enum Request {
  Sessions,
  Open {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    resume: Option<DaemonResumeCursor>,
  },
  New {
    #[serde(default)]
    cwd: Option<String>,
  },
  Prompt {
    text: String,
    mode: PromptMode,
    #[serde(default)]
    admission_id: Option<String>,
    #[serde(default)]
    images: Vec<PromptImage>,
  },
  Abort,
  Memory {
    #[serde(default)]
    node: Option<MemoryZoom>,
  },
  Run {
    command: Map<String, Value>,
  },
  Export {
    format: ExportFormat,
  },
  Delete {
    session_id: String,
  },
  Rename {
    session_id: String,
    name: String,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExportFormat {
  Html,
  Jsonl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PromptMode {
  Steer,
  FollowUp,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PromptImage {
  pub(crate) data: String,
  pub(crate) mime_type: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct EventCursor<'a> {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub(crate) generation: Option<&'a str>,
  pub(crate) sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
  tag = "type",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub(crate) enum ServerFrame<'a> {
  Hello {
    protocol: u32,
    build: &'a str,
    ops: &'a [&'a str],
  },
  Reply {
    id: u64,
    data: Value,
  },
  Failure {
    id: u64,
    error: String,
  },
  Event {
    event: &'a SessionEvent,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<EventCursor<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<String>,
  },
  Resync {
    reason: String,
  },
  Unavailable {
    error: String,
  },
  Unpaired {
    error: &'a str,
  },
}

impl ServerFrame<'_> {
  pub(crate) fn to_text(&self) -> String {
    serde_json::to_string(self).unwrap_or_else(|error| {
      serde_json::json!({ "type": "failure", "id": 0, "error": format!("encode: {error}") })
        .to_string()
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn requests_decode_from_the_tab_shapes() {
    let decode = |text: &str| serde_json::from_str::<ClientFrame>(text).unwrap();
    assert_eq!(
      decode(r#"{"id":1,"op":"open","path":null}"#),
      ClientFrame {
        id: 1,
        request: Request::Open {
          session_id: None,
          path: None,
          resume: None
        }
      }
    );
    assert_eq!(
      decode(r#"{"id":1,"op":"open","sessionId":"s","resume":{"generation":"g","sequence":4}}"#),
      ClientFrame {
        id: 1,
        request: Request::Open {
          session_id: Some("s".to_string()),
          path: None,
          resume: Some(DaemonResumeCursor {
            active_session_id: None,
            generation: Some("g".to_string()),
            sequence: Some(4),
            event_sequence: None,
          })
        }
      }
    );
    assert_eq!(
      decode(r#"{"id":2,"op":"new"}"#),
      ClientFrame {
        id: 2,
        request: Request::New { cwd: None }
      }
    );
    assert_eq!(
      decode(r#"{"id":2,"op":"new","cwd":"/w"}"#),
      ClientFrame {
        id: 2,
        request: Request::New {
          cwd: Some("/w".to_string())
        }
      }
    );
    assert_eq!(
      decode(r#"{"id":2,"op":"prompt","text":"hi","mode":"followUp"}"#),
      ClientFrame {
        id: 2,
        request: Request::Prompt {
          text: "hi".to_string(),
          mode: PromptMode::FollowUp,
          admission_id: None,
          images: Vec::new(),
        }
      }
    );
    assert_eq!(
      decode(
        r#"{"id":2,"op":"prompt","text":"hi","mode":"steer","admissionId":"a1","images":[{"data":"AA==","mimeType":"image/png"}]}"#
      ),
      ClientFrame {
        id: 2,
        request: Request::Prompt {
          text: "hi".to_string(),
          mode: PromptMode::Steer,
          admission_id: Some("a1".to_string()),
          images: vec![PromptImage {
            data: "AA==".to_string(),
            mime_type: "image/png".to_string()
          }],
        }
      }
    );
    assert_eq!(
      decode(r#"{"id":3,"op":"memory","node":{"id":8,"count":4}}"#),
      ClientFrame {
        id: 3,
        request: Request::Memory {
          node: Some(MemoryZoom { id: 8, count: 4 })
        }
      }
    );
    assert_eq!(
      decode(r#"{"id":4,"op":"abort"}"#),
      ClientFrame {
        id: 4,
        request: Request::Abort
      }
    );
    assert_eq!(
      decode(r#"{"id":5,"op":"run","command":{"type":"get_queue"}}"#),
      ClientFrame {
        id: 5,
        request: Request::Run {
          command: Map::from_iter([("type".to_string(), json!("get_queue"))])
        }
      }
    );
  }

  #[test]
  fn export_requests_decode_by_format() {
    let decode = |text: &str| serde_json::from_str::<ClientFrame>(text).unwrap();
    assert_eq!(
      [
        decode(r#"{"id":6,"op":"export","format":"html"}"#),
        decode(r#"{"id":7,"op":"export","format":"jsonl"}"#),
      ],
      [
        ClientFrame {
          id: 6,
          request: Request::Export {
            format: ExportFormat::Html
          }
        },
        ClientFrame {
          id: 7,
          request: Request::Export {
            format: ExportFormat::Jsonl
          }
        },
      ]
    );
  }

  #[test]
  fn server_frames_encode_tagged() {
    assert_eq!(
      serde_json::to_value(ServerFrame::Failure {
        id: 7,
        error: "no".to_string()
      })
      .unwrap(),
      json!({ "type": "failure", "id": 7, "error": "no" })
    );
    assert_eq!(
      serde_json::to_value(ServerFrame::Event {
        event: &SessionEvent::AgentStart,
        cursor: None,
        report: None,
      })
      .unwrap(),
      json!({ "type": "event", "event": { "type": "agent_start" } })
    );
    assert_eq!(
      serde_json::to_value(ServerFrame::Event {
        event: &SessionEvent::AgentStart,
        cursor: Some(EventCursor {
          generation: Some("g"),
          sequence: 9
        }),
        report: None,
      })
      .unwrap(),
      json!({
          "type": "event",
          "event": { "type": "agent_start" },
          "cursor": { "generation": "g", "sequence": 9 },
      })
    );
    assert_eq!(
      serde_json::to_value(ServerFrame::Hello {
        protocol: PROTOCOL_VERSION,
        build: "b",
        ops: &OPS,
      })
      .unwrap(),
      json!({
          "type": "hello", "protocol": 3, "build": "b",
          "ops": ["sessions", "open", "new", "prompt", "abort", "memory", "run", "export", "delete", "rename"],
      })
    );
    assert_eq!(
      serde_json::to_value(ServerFrame::Unpaired { error: "no" }).unwrap(),
      json!({ "type": "unpaired", "error": "no" })
    );
  }
}

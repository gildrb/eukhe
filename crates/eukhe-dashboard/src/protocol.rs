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
#[path = "protocol_tests.rs"]
mod tests;

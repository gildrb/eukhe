use anyhow::{Context, Result};
use eukhe_types::session::{AgentMessage, FileEntry};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub enum TranscriptItem {
  UserMessage {
    text: String,
  },
  Assistant {
    blocks: Vec<crate::transcript::chat::MessageBlock>,
    has_tool_calls: bool,
  },
  ToolCall {
    id: String,
    name: String,
    arguments: String,
  },
  ToolResult {
    tool_call_id: String,
    tool_name: String,
    text: String,
    content: Vec<serde_json::Value>,
    details: serde_json::Value,
    is_error: bool,
  },
  BashExecution {
    command: String,
    output: String,
    exit_code: Option<i64>,
    cancelled: bool,
    omitted: Option<eukhe_types::output::OmittedOutput>,
    artifact: Option<String>,
    excluded: bool,
  },
  ModelChange {
    provider: String,
    model_id: String,
  },
  SystemNote {
    text: String,
  },
  CustomRow {
    entry: crate::transcript::chat::ChatEntry,
  },
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
  Item(TranscriptItem),
  End,
}

pub trait SessionStream: Send {
  /// # Errors
  fn poll(&mut self) -> Result<SessionEvent>;
}

pub struct JsonlSessionStream {
  entries: std::vec::IntoIter<FileEntry>,
  pending: Vec<TranscriptItem>,
  finished: bool,
}

impl JsonlSessionStream {
  #[must_use]
  pub fn from_entries(entries: Vec<FileEntry>) -> Self {
    Self {
      entries: entries.into_iter(),
      pending: Vec::new(),
      finished: false,
    }
  }

  /// # Errors
  pub fn from_path(path: &Path) -> Result<Self> {
    let raw = std::fs::read_to_string(path)
      .with_context(|| format!("reading session {}", path.display()))?;
    let entries = parse_jsonl(&raw)?;
    Ok(Self::from_entries(entries))
  }
}

/// # Errors
pub fn parse_jsonl(raw: &str) -> Result<Vec<FileEntry>> {
  let mut entries = Vec::new();
  for (i, line) in raw.lines().enumerate() {
    if line.trim().is_empty() {
      continue;
    }
    match serde_json::from_str::<FileEntry>(line) {
      Ok(entry) => entries.push(entry),
      Err(e) => {
        return Err(anyhow::anyhow!("line {}: {}", i + 1, e))
          .with_context(|| format!("parsing session entry {}", i + 1))
      }
    }
  }
  Ok(entries)
}

#[must_use]
pub fn entry_to_items(entry: &FileEntry) -> Vec<TranscriptItem> {
  match entry {
    FileEntry::Message { message, .. } => message_to_items(message),
    FileEntry::ModelChange { payload, .. } => vec![TranscriptItem::ModelChange {
      provider: payload.provider.clone(),
      model_id: payload.model_id.clone(),
    }],
    FileEntry::CustomMessage { payload, .. } => {
      crate::transcript::custom_message::custom_message_entries(
        &eukhe_types::custom_type::CustomType::parse(&payload.custom_type),
        &payload.content,
        payload.display,
        payload.details.as_ref(),
      )
      .into_iter()
      .map(|entry| TranscriptItem::CustomRow { entry })
      .collect()
    }
    _ => Vec::new(),
  }
}

fn message_to_items(message: &AgentMessage) -> Vec<TranscriptItem> {
  match message {
    AgentMessage::User(u) => {
      let text = user_display_text(&u.content);
      if let Some(entries) = crate::transcript::custom_message::skill_invocation_entries(&text) {
        entries
          .into_iter()
          .map(|entry| TranscriptItem::CustomRow { entry })
          .collect()
      } else {
        vec![TranscriptItem::UserMessage { text }]
      }
    }
    AgentMessage::Assistant(a) => {
      let mut items = Vec::new();
      let mut blocks = Vec::new();
      let mut has_tool_calls = false;
      for block in &a.content {
        match block {
          eukhe_types::ai::AssistantContentBlock::Text(t) => {
            if !t.text.trim().is_empty() {
              blocks.push(crate::transcript::chat::MessageBlock::Text(
                t.text.to_string(),
              ));
            }
          }
          eukhe_types::ai::AssistantContentBlock::Thinking(t) => {
            if !t.thinking.trim().is_empty() {
              blocks.push(crate::transcript::chat::MessageBlock::Thinking(
                t.thinking.to_string(),
              ));
            }
          }
          eukhe_types::ai::AssistantContentBlock::ToolCall(tc) => {
            has_tool_calls = true;
            items.push(TranscriptItem::ToolCall {
              id: tc.id.clone(),
              name: tc.name.clone(),
              arguments: serde_json::to_string(&tc.arguments).unwrap_or_default(),
            });
          }
        }
      }
      items.insert(
        0,
        TranscriptItem::Assistant {
          blocks,
          has_tool_calls,
        },
      );
      items
    }
    AgentMessage::ToolResult(t) => vec![TranscriptItem::ToolResult {
      tool_call_id: t.tool_call_id.clone(),
      tool_name: t.tool_name.clone(),
      text: tool_result_text(&t.content),
      content: t
        .content
        .iter()
        .map(|block| match serde_json::to_value(block) {
          Ok(value) => value,
          Err(_) => serde_json::Value::Null,
        })
        .collect(),
      details: t.details.clone().unwrap_or(serde_json::Value::Null),
      is_error: t.is_error,
    }],
    AgentMessage::BashExecution(b) => vec![TranscriptItem::BashExecution {
      command: b.command.clone(),
      output: b.output.clone(),
      exit_code: b.exit_code,
      cancelled: b.cancelled,
      omitted: b.omitted,
      artifact: b.artifact.clone(),
      excluded: b.exclude_from_context.unwrap_or(false),
    }],
    _ => Vec::new(),
  }
}

fn tool_result_text(content: &[eukhe_types::ai::UserContentBlock]) -> String {
  content
    .iter()
    .map(|block| block.tagged_text().unwrap_or_default())
    .collect::<Vec<_>>()
    .join("\n")
}

fn user_display_text(content: &eukhe_types::ai::UserContent) -> String {
  let text = content.text();
  if !text.is_empty() {
    return text;
  }
  match content {
    eukhe_types::ai::UserContent::Blocks(blocks) if !blocks.is_empty() => "[image]".to_string(),
    eukhe_types::ai::UserContent::Blocks(_) | eukhe_types::ai::UserContent::Text(_) => {
      String::new()
    }
  }
}

impl SessionStream for JsonlSessionStream {
  fn poll(&mut self) -> Result<SessionEvent> {
    loop {
      if let Some(item) = self.pending.first().cloned() {
        self.pending.remove(0);
        return Ok(SessionEvent::Item(item));
      }
      if self.finished {
        return Ok(SessionEvent::End);
      }
      match self.entries.next() {
        Some(entry) => {
          let mut items = entry_to_items(&entry).into_iter();
          let Some(first) = items.next() else {
            continue;
          };
          self.pending = items.collect();
          return Ok(SessionEvent::Item(first));
        }
        None => {
          self.finished = true;
        }
      }
    }
  }
}

#[cfg(test)]
mod tests;

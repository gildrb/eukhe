//! Presence validation uses the wire's existing entry-data schemas, but never
//! copies text, image, tool-output or summary payloads just to count a row.

use eukhe_chord::json::JsonValue;
use eukhe_durable::entries::CompactionData;

use super::{
  entry_model_message, hidden_input, BashEntryData, BranchSummaryData, CustomEntryData,
  DeserializeOwned, EntryRecord, Map, Message, Value, ASSISTANT_ENTRY, BASH_ENTRY,
  BRANCH_SUMMARY_ENTRY, COMPACTION_ENTRY, COMPACTION_SUMMARY_ENTRY, CUSTOM_ENTRY,
  TOOL_RESULT_ENTRY, USER_ENTRY,
};

pub(crate) fn entry_has_wire_message(entry: &EntryRecord) -> bool {
  let first = entry_model_message(entry);
  match entry.kind.as_str() {
    kind if kind == USER_ENTRY.kind() || kind == TOOL_RESULT_ENTRY.kind() => first.is_some(),
    // Every typed pi-ai assistant field has a wire representation; pending
    // and deferred are normalized to stop by assistant_wire_message.
    kind if kind == ASSISTANT_ENTRY.kind() => first.and_then(Message::as_assistant).is_some(),
    kind if kind == COMPACTION_ENTRY.kind() => {
      valid_data::<CompactionData>(entry, &["reason", "summary"])
    }
    kind if kind == CUSTOM_ENTRY.kind() => valid_data::<CustomEntryData>(
      entry,
      &["customType", "content", "display", "input", "origin"],
    ),
    kind if kind == BASH_ENTRY.kind() => valid_data::<BashEntryData>(
      entry,
      &[
        "command",
        "output",
        "exitCode",
        "cancelled",
        "omitted",
        "artifact",
        "excludeFromContext",
      ],
    ),
    kind if kind == BRANCH_SUMMARY_ENTRY.kind() => {
      valid_data::<BranchSummaryData>(entry, &["summary", "fromId", "fromHook", "timestamp"])
    }
    kind if kind == COMPACTION_SUMMARY_ENTRY.kind() => {
      matches!(entry.data, Some(JsonValue::Object(_)))
    }
    _ => false,
  }
}

// Keep the original decoder's required/optional and malformed-field rules.
// Details and unknown fields accept arbitrary JSON and need no projection.
fn valid_data<T: DeserializeOwned>(entry: &EntryRecord, fields: &[&str]) -> bool {
  let Some(JsonValue::Object(data)) = &entry.data else {
    return false;
  };
  let mut projected = Map::new();
  for &field in fields {
    let Some(value) = data.get(field) else {
      continue;
    };
    let value = match field {
      "content" => content_shape(value),
      "summary" => summary_shape(value),
      "customType" | "command" | "output" | "artifact" | "fromId" => string_shape(value),
      _ => Value::from(value),
    };
    projected.insert(field.to_owned(), value);
  }
  serde_json::from_value::<T>(Value::Object(projected)).is_ok()
}

// Empty strings retain string acceptance without copying the payload. Null
// remains distinct for optional fields; any other shape still fails String.
fn string_shape(value: &JsonValue) -> Value {
  match value {
    JsonValue::String(_) => Value::String(String::new()),
    JsonValue::Null => Value::Null,
    _ => Value::Bool(false),
  }
}

fn content_shape(value: &JsonValue) -> Value {
  match value {
    JsonValue::String(_) => Value::String(String::new()),
    JsonValue::Array(blocks) => Value::Array(
      blocks
        .iter()
        .map(|block| {
          let JsonValue::Object(block) = block else {
            return Value::Bool(false);
          };
          let mut projected = Map::new();
          for key in [
            "type",
            "text",
            "textSignature",
            "cacheBreakpoint",
            "data",
            "mimeType",
          ] {
            if let Some(value) = block.get(key) {
              let value = if matches!(key, "type" | "cacheBreakpoint") {
                Value::from(value)
              } else {
                string_shape(value)
              };
              projected.insert(key.to_owned(), value);
            }
          }
          Value::Object(projected)
        })
        .collect(),
    ),
    JsonValue::Null => Value::Null,
    _ => Value::Bool(false),
  }
}

fn summary_shape(value: &JsonValue) -> Value {
  let JsonValue::Object(summary) = value else {
    return string_shape(value);
  };
  let mut projected = Map::new();
  for key in ["summary", "readFiles", "modifiedFiles"] {
    if let Some(value) = summary.get(key) {
      let value = match value {
        JsonValue::Array(files) if key != "summary" => {
          Value::Array(files.iter().map(string_shape).collect())
        }
        _ => string_shape(value),
      };
      projected.insert(key.to_owned(), value);
    }
  }
  Value::Object(projected)
}

pub(crate) fn wire_message_counts<'a>(
  entries: impl Iterator<Item = &'a EntryRecord>,
) -> eukhe_core::session::window::WindowStats {
  let mut counts = eukhe_core::session::window::WindowStats::default();
  for entry in entries {
    if !entry_has_wire_message(entry) {
      continue;
    }
    counts.total_messages += 1;
    if entry.kind != USER_ENTRY.kind()
      && entry.kind != TOOL_RESULT_ENTRY.kind()
      && entry.kind != ASSISTANT_ENTRY.kind()
    {
      continue;
    }
    if hidden_input(entry).is_some() {
      continue;
    }
    match entry_model_message(entry) {
      Some(Message::User(_)) => counts.user_messages += 1,
      Some(Message::Assistant(message)) => {
        counts.assistant_messages += 1;
        counts.tool_calls += u64::try_from(message.tool_calls().count()).unwrap_or(u64::MAX);
      }
      Some(Message::ToolResult(_)) => counts.tool_results += 1,
      Some(Message::System(_)) | None => {}
    }
  }
  counts
}

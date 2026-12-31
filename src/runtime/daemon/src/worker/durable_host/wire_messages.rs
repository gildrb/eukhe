use std::sync::Arc;

use eukhe_core::session::context::compaction::compaction_summary_text;
use eukhe_core::session::context::messages::JOB_SETTLED_CUSTOM_TYPE;
use eukhe_core::storage::{
  custom_entry_content, hidden_input, BashEntryData, BranchSummaryData, CustomEntryData,
  HiddenInput, BASH_ENTRY, BRANCH_SUMMARY_ENTRY, COMPACTION_SUMMARY_ENTRY, CUSTOM_ENTRY,
};
use eukhe_durable::entries::UserData;
use eukhe_durable::entries::{ASSISTANT_ENTRY, COMPACTION_ENTRY, TOOL_RESULT_ENTRY, USER_ENTRY};
use eukhe_durable::types::{EntryData as _, EntryRecord};
use eukhe_types::ai;
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::pi_ai::{self, AssistantContentBlock, AssistantMessage, Message};
use eukhe_types::session::AgentMessage;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Map, Value};

mod presence;
pub(crate) use presence::{entry_has_wire_message, wire_message_counts};

#[must_use]
pub(crate) fn entry_model_message(entry: &EntryRecord) -> Option<&Message> {
  entry.model.as_deref().and_then(<[Message]>::first)
}

#[must_use]
pub fn entry_wire_message(entry: &EntryRecord) -> Option<Value> {
  entry_wire_message_with(entry, 0)
}

pub(crate) fn entry_wire_timestamp(entry: &EntryRecord) -> Option<u64> {
  if !entry_has_wire_message(entry) {
    return None;
  }
  if entry.kind == COMPACTION_SUMMARY_ENTRY.kind() {
    return Value::from(entry.data.as_ref()?.get("timestamp")?).as_u64();
  }
  Some(entry_timestamp(entry))
}

#[must_use]
pub fn assistant_wire_message(message: &AssistantMessage) -> Option<AgentMessage> {
  let mut value = serde_json::to_value(message).ok()?;
  if let Value::Object(object) = &mut value {
    if matches!(
      object.get("stopReason").and_then(Value::as_str),
      Some("pending" | "deferred")
    ) {
      object.insert("stopReason".to_owned(), Value::from("stop"));
    }
    if let Some(raw) = object.get("rawStopReason").cloned() {
      object.insert("stopReasonRaw".to_owned(), raw);
    }
  }
  (serde_json::from_value(value)).map_or_else(
    |error| {
      eprintln!("eukhe-daemon worker: dropped an assistant message the wire cannot carry: {error}");
      None
    },
    Some,
  )
}

pub(super) fn partial_wire_message(message: &mut AssistantMessage) -> Option<AgentMessage> {
  let content = std::mem::take(&mut message.content);
  let mut frame = assistant_wire_message(message);
  message.content = content;
  if let Some(AgentMessage::Assistant(wire)) = &mut frame {
    wire.content.reserve_exact(message.content.len());
    for block in &message.content {
      wire.content.push(match block {
        AssistantContentBlock::Text(pi_ai::TextContent {
          text,
          text_signature,
          cache_breakpoint,
        }) => ai::AssistantContentBlock::Text(ai::TextContent {
          text: Arc::clone(text),
          text_signature: text_signature.clone(),
          cache_breakpoint: *cache_breakpoint,
          rest: Map::new(),
        }),
        AssistantContentBlock::Thinking(pi_ai::ThinkingContent {
          thinking,
          thinking_signature,
          redacted,
        }) => ai::AssistantContentBlock::Thinking(ai::ThinkingContent {
          thinking: Arc::clone(thinking),
          thinking_signature: thinking_signature.clone(),
          redacted: *redacted,
          rest: Map::new(),
        }),
        AssistantContentBlock::ToolCall(_) => to_wire(block)?,
      });
    }
  }
  frame
}

pub(crate) fn to_wire<T: Serialize, U: DeserializeOwned>(value: &T) -> Option<U> {
  (serde_json::to_value(value).and_then(serde_json::from_value)).map_or_else(
    |error| {
      eprintln!(
        "eukhe-daemon worker: dropped a value the wire cannot carry ({}): {error}",
        std::any::type_name::<U>()
      );
      None
    },
    |wire| Some(wire),
  )
}

#[must_use]
pub fn transcript_messages(entries: &[EntryRecord]) -> Vec<Value> {
  transcript_messages_of(entries)
}

pub(crate) fn transcript_messages_of<'a>(
  entries: impl IntoIterator<Item = &'a EntryRecord>,
) -> Vec<Value> {
  transcript_rows(entries).collect()
}

pub(crate) fn transcript_rows<'a, I>(entries: I) -> impl Iterator<Item = Value> + use<'a, I>
where
  I: IntoIterator<Item = &'a EntryRecord>,
{
  let mut context_tokens = 0;
  let mut previous: Option<&'a EntryRecord> = None;
  entries.into_iter().filter_map(move |entry| {
    let covered = entry.kind.as_str() == USER_ENTRY.kind()
      && previous.is_some_and(|row| {
        row.kind.as_str() == CUSTOM_ENTRY.kind()
          && row.model.is_none()
          && entry_data::<CustomEntryData>(row).is_some_and(|data| data.input)
      });
    previous = Some(entry);
    if covered {
      return None;
    }
    let message = entry_wire_message_with(entry, context_tokens);
    if let Some(tokens) = assistant_context_tokens(entry) {
      context_tokens = tokens;
    }
    message
  })
}

pub(crate) fn entry_wire_message_with(entry: &EntryRecord, tokens_before: u64) -> Option<Value> {
  let kind = entry.kind.as_str();
  let first = entry_model_message(entry);
  if let Some(hidden) = hidden_input(entry) {
    return Some(hidden_message(&hidden));
  }
  if let Some(report) = job_settled_report(entry) {
    return Some(report);
  }
  if kind == USER_ENTRY.kind() || kind == TOOL_RESULT_ENTRY.kind() {
    return first.and_then(|message| serde_json::to_value(message).ok());
  }
  if kind == ASSISTANT_ENTRY.kind() {
    return first
      .and_then(Message::as_assistant)
      .and_then(assistant_wire_message)
      .and_then(|message| serde_json::to_value(message).ok());
  }
  if kind == COMPACTION_ENTRY.kind() {
    let summary = compaction_summary_text(entry).ok()?;
    return Some(json!({
        "role": "compactionSummary",
        "summary": summary,
        "tokensBefore": tokens_before,
        "timestamp": entry_timestamp(entry),
    }));
  }
  if kind == CUSTOM_ENTRY.kind() {
    return custom_message(entry);
  }
  if kind == BASH_ENTRY.kind() {
    return bash_message(entry);
  }
  if kind == BRANCH_SUMMARY_ENTRY.kind() {
    let data: BranchSummaryData = entry_data(entry)?;
    return Some(json!({
        "role": "branchSummary",
        "summary": data.summary,
        "fromId": data.from_id,
        "timestamp": first.map_or(data.timestamp, Message::timestamp),
    }));
  }
  if kind == COMPACTION_SUMMARY_ENTRY.kind() {
    let Value::Object(mut object) = Value::from(entry.data.as_ref()?) else {
      return None;
    };
    object.insert("role".to_owned(), Value::from("compactionSummary"));
    return Some(Value::Object(object));
  }
  None
}

pub(crate) fn assistant_context_tokens(entry: &EntryRecord) -> Option<u64> {
  if entry.kind != ASSISTANT_ENTRY.kind() {
    return None;
  }
  let message = entry_model_message(entry).and_then(Message::as_assistant)?;
  Some(eukhe_ai::utils::context_tokens::calculate_context_tokens(
    &message.usage,
  ))
}

fn custom_message(entry: &EntryRecord) -> Option<Value> {
  let data: CustomEntryData = entry_data(entry)?;
  let content = custom_entry_content(entry.model.as_deref(), &data)
    .and_then(|content| serde_json::to_value(content).ok())
    .unwrap_or_else(|| Value::from(""));
  let mut message = Map::new();
  message.insert("role".to_owned(), Value::from("custom"));
  message.insert("customType".to_owned(), Value::from(data.custom_type));
  message.insert("content".to_owned(), content);
  message.insert("display".to_owned(), Value::from(data.display));
  if let Some(details) = data.details {
    message.insert("details".to_owned(), details);
  }
  message.insert("timestamp".to_owned(), Value::from(entry_timestamp(entry)));
  Some(Value::Object(message))
}

fn job_settled_report(entry: &EntryRecord) -> Option<Value> {
  if entry.kind != USER_ENTRY.kind() {
    return None;
  }
  let origin = UserData::decode(entry.data.as_ref()).ok()?.origin;
  let InputOrigin::Report {
    report: Report::JobSettled { job, status },
  } = &origin
  else {
    return None;
  };
  let Some(Message::User(message)) = entry.model.as_deref().and_then(<[Message]>::first) else {
    return None;
  };
  Some(json!({
      "role": "custom",
      "customType": JOB_SETTLED_CUSTOM_TYPE,
      "content": message.content,
      "display": true,
      "details": { "job": job.as_str(), "status": status.label(), "origin": origin },
      "timestamp": message.timestamp,
  }))
}

fn hidden_message(hidden: &HiddenInput<'_>) -> Value {
  json!({
      "role": "custom",
      "customType": hidden.custom_type,
      "content": hidden.message.content,
      "display": false,
      "details": hidden.details(),
      "timestamp": hidden.message.timestamp,
  })
}

fn bash_message(entry: &EntryRecord) -> Option<Value> {
  let data: BashEntryData = entry_data(entry)?;
  let mut message = Map::new();
  message.insert("role".to_owned(), Value::from("bashExecution"));
  message.insert("command".to_owned(), Value::from(data.command));
  message.insert("output".to_owned(), Value::from(data.output));
  if let Some(exit_code) = data.exit_code {
    message.insert("exitCode".to_owned(), Value::from(exit_code));
  }
  message.insert("cancelled".to_owned(), Value::from(data.cancelled));
  if let Some(omitted) = data.omitted {
    message.insert("omitted".to_owned(), serde_json::json!(omitted));
  }
  if let Some(path) = data.artifact {
    message.insert("artifact".to_owned(), Value::from(path));
  }
  if let Some(exclude) = data.exclude_from_context {
    message.insert("excludeFromContext".to_owned(), Value::from(exclude));
  }
  message.insert("timestamp".to_owned(), Value::from(entry_timestamp(entry)));
  Some(Value::Object(message))
}

pub(crate) fn entry_data<T: DeserializeOwned>(entry: &EntryRecord) -> Option<T> {
  serde_json::from_value(Value::from(entry.data.as_ref()?)).ok()
}

fn entry_timestamp(entry: &EntryRecord) -> u64 {
  if let Some(message) = entry_model_message(entry) {
    return message.timestamp();
  }
  entry
    .data
    .as_ref()
    .and_then(|data| data.get("timestamp"))
    .and_then(|timestamp| Value::from(timestamp).as_u64())
    .unwrap_or(0)
}

#[cfg(test)]
#[path = "wire_messages/tests.rs"]
mod tests;

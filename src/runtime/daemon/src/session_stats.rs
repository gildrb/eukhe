use std::borrow::Borrow;
use std::path::Path;

use crate::types::{message_role, BlockKind, MessageRole};
use eukhe_core::storage::history::window::WindowStats;
use eukhe_tokens::MessageParts;
use serde_json::{json, Value};

use eukhe_types::usage::{calculate_context_tokens, valid_assistant_usage};

use crate::commands::state_getters::ContextMeter;
use crate::session_store::{EntryType, SessionFile};

#[must_use]
pub fn session_stats(store: &SessionFile, meter: Option<&ContextMeter>) -> Value {
  let (durable_messages, boundary) = kept_region_messages(store);
  let mut counts = count_messages(durable_messages);
  if let (None, Some(window)) = (boundary, &store.window) {
    let older = &window.older_path_stats;
    counts.user_messages = counts.user_messages.saturating_add(older.user_messages);
    counts.assistant_messages = counts
      .assistant_messages
      .saturating_add(older.assistant_messages);
    counts.tool_results = counts.tool_results.saturating_add(older.tool_results);
    counts.tool_calls = counts.tool_calls.saturating_add(older.tool_calls);
    counts.input = counts.input.saturating_add(older.input);
    counts.output = counts.output.saturating_add(older.output);
    counts.cache_read = counts.cache_read.saturating_add(older.cache_read);
    counts.cache_write = counts.cache_write.saturating_add(older.cache_write);
    counts.cost += older.cost;
    counts.total_messages = counts.total_messages.saturating_add(older.total_messages);
  }
  let mut stats = totals(Some(&store.path), store.session_id(), &counts);
  if let Some(usage) = store_context_usage(store, meter) {
    stats["contextUsage"] = usage;
  }
  stats
}

pub(crate) fn totals(path: Option<&Path>, session_id: &str, counts: &WindowStats) -> Value {
  let total = counts
    .input
    .saturating_add(counts.output)
    .saturating_add(counts.cache_read)
    .saturating_add(counts.cache_write);
  json!({
      "sessionFile": path.map(Path::to_string_lossy),
      "sessionId": session_id,
      "userMessages": counts.user_messages,
      "assistantMessages": counts.assistant_messages,
      "toolCalls": counts.tool_calls,
      "toolResults": counts.tool_results,
      "totalMessages": counts.total_messages,
      "tokens": {
          "input": counts.input,
          "output": counts.output,
          "cacheRead": counts.cache_read,
          "cacheWrite": counts.cache_write,
          "total": total,
      },
      "cost": counts.cost,
  })
}

pub(crate) fn count_row(mut counts: WindowStats, message: &Value) -> (WindowStats, Option<&Value>) {
  counts.total_messages += 1;
  match message_role(message) {
    Some(MessageRole::User) => counts.user_messages += 1,
    Some(MessageRole::Assistant) => {
      counts.assistant_messages += 1;
      counts.tool_calls += tool_call_count(message);
      return (counts, Some(message));
    }
    Some(MessageRole::ToolResult) => counts.tool_results += 1,
    Some(MessageRole::Custom | MessageRole::Other) | None => {}
  }
  (counts, None)
}

pub(crate) fn count_messages(
  messages: impl IntoIterator<Item = impl Borrow<Value>>,
) -> WindowStats {
  messages
    .into_iter()
    .fold(WindowStats::default(), |counts, row| {
      let (mut counts, assistant) = count_row(counts, row.borrow());
      if let Some(usage) = assistant.and_then(|message| message.get("usage")) {
        counts.record_usage(usage);
      }
      counts
    })
}

fn kept_region_messages(store: &SessionFile) -> (impl Iterator<Item = &Value> + '_, Option<usize>) {
  let entries = store.entries();
  let chain = store.branch_bridged_positions();
  let boundary = chain
    .iter()
    .rev()
    .find(|position| entries[**position].type_ == EntryType::Compaction)
    .map(|compaction| {
      entries[*compaction]
        .fields
        .get("firstKeptEntryId")
        .and_then(Value::as_str)
        .and_then(|id| chain.iter().find(|position| entries[**position].id == id))
        .unwrap_or(compaction)
    })
    .copied();
  let first = boundary.unwrap_or_default();
  let messages = chain
    .into_iter()
    .filter(move |position| *position >= first)
    .map(move |position| &entries[position])
    .filter(|entry| entry.type_ == EntryType::Message)
    .filter_map(|entry| entry.fields.get("message"));
  (messages, boundary)
}

pub(crate) fn store_context_usage(
  store: &SessionFile,
  meter: Option<&ContextMeter>,
) -> Option<Value> {
  let ContextMeter { window, tokenizer } = meter?;
  let branch = store.branch();
  let context_window = *window;
  let compaction_index = branch
    .iter()
    .rposition(|entry| entry.type_ == EntryType::Compaction);
  if let Some(compaction_index) = compaction_index {
    let post_compaction_usage = branch
      .iter()
      .rev()
      .take(branch.len() - compaction_index - 1)
      .filter_map(|entry| entry.fields.get("message"))
      .find_map(valid_assistant_usage);
    let usable = post_compaction_usage.is_some_and(|usage| calculate_context_tokens(usage) > 0);
    if !usable {
      return Some(json!({
          "tokens": Value::Null,
          "contextWindow": context_window,
          "percent": Value::Null,
      }));
    }
  }

  let (base, trailing) = branch
    .iter()
    .enumerate()
    .rev()
    .filter(|(_, entry)| entry.type_ == EntryType::Message)
    .find_map(|(index, entry)| {
      let usage = valid_assistant_usage(entry.fields.get("message")?)?;
      Some((calculate_context_tokens(usage), &branch[index + 1..]))
    })
    .unwrap_or((0, branch.as_slice()));
  let tokens = trailing
    .iter()
    .filter(|entry| entry.type_ == EntryType::Message)
    .filter_map(|entry| entry.fields.get("message"))
    .map(|message| tokenizer.count_message(&MessageParts::from_wire(message)))
    .fold(base, u64::saturating_add);
  let percent = tokens as f64 / context_window as f64 * 100.0;
  Some(json!({
      "tokens": tokens,
      "contextWindow": context_window,
      "percent": percent,
  }))
}

fn tool_call_count(message: &Value) -> u64 {
  message
    .get("content")
    .and_then(Value::as_array)
    .map_or_default(|blocks| {
      blocks
        .iter()
        .filter(|block| BlockKind::of(block) == BlockKind::ToolCall)
        .count() as u64
    })
}

#[cfg(test)]
mod tests;

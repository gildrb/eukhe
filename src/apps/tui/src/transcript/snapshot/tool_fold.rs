use super::{AssistantMessage, ChatEntry, MessageBlock, ToolCallCard, Value};
use crate::transcript::tool_card::ToolRun;
use eukhe_types::ai::{AssistantContentBlock, StopReason};

fn matching_cards<'a>(
  chat: &'a mut [ChatEntry],
  id: &'a str,
) -> impl Iterator<Item = (usize, &'a mut ToolCallCard)> {
  chat
    .iter_mut()
    .enumerate()
    .rev()
    .filter_map(move |(index, entry)| {
      let ChatEntry::Tool(card) = entry else {
        return None;
      };
      (card.id == id).then_some((index, card.as_mut()))
    })
}

fn live_card<'a>(chat: &'a mut [ChatEntry], id: &'a str) -> Option<(usize, &'a mut ToolCallCard)> {
  matching_cards(chat, id).find(|(_, card)| !card.is_aborted())
}

pub fn apply_streamed_tool_card(
  view: &mut crate::render::view::AgentView,
  id: &str,
  name: &str,
  args: &Value,
) {
  if id.is_empty() || name.is_empty() {
    return;
  }
  let name = crate::transcript::tool_card::ToolName::from(name);
  if let Some((index, card)) = live_card(&mut view.chat, id) {
    card.name = name;
    card.args = args.clone();
    view.mark_entry_stale(index);
  } else {
    view.push_entry(ChatEntry::Tool(Box::new(ToolCallCard {
      id: id.to_string(),
      name,
      args: args.clone(),
      run: ToolRun::Queued,
    })));
  }
}

pub fn settle_pending_tool_cards<S: std::hash::BuildHasher + Default>(
  view: &mut crate::render::view::AgentView,
  pending: &mut std::collections::HashSet<String, S>,
  aborted: &mut std::collections::HashSet<String, S>,
  text: &str,
) {
  for tool_call_id in pending.drain() {
    aborted.insert(tool_call_id.clone());
    let newest = matching_cards(&mut view.chat, &tool_call_id).next();
    if let Some((index, card)) = newest {
      let taken = std::mem::take(card);
      *card = taken.abort(text, std::time::Instant::now());
      view.mark_entry_stale(index);
    }
  }
}

pub fn apply_tool_execution_start(
  view: &mut crate::render::view::AgentView,
  tool_call_id: &str,
  tool_name: &str,
  args: Value,
) {
  if let Some((index, card)) = live_card(&mut view.chat, tool_call_id) {
    let mut started = std::mem::take(card).start(std::time::Instant::now());
    if started.name.as_str().is_empty() && !tool_name.is_empty() {
      started.name = crate::transcript::tool_card::ToolName::from(tool_name);
    }
    if !args.is_null() {
      started.args = args;
    }
    *card = started;
    view.mark_entry_stale(index);
    return;
  }
  view.push_entry(ChatEntry::Tool(Box::new(ToolCallCard {
    id: tool_call_id.to_string(),
    name: crate::transcript::tool_card::ToolName::from(tool_name),
    args,
    run: ToolRun::Running {
      started_at: Some(std::time::Instant::now()),
    },
  })));
}

pub struct AssistantErrorRow {
  pub text: String,
  pub aborted: bool,
}

#[must_use]
pub fn is_superseded_attempt_row(entry: &ChatEntry) -> bool {
  matches!(
      entry,
      ChatEntry::Assistant(assistant)
          if assistant.error.is_some()
              && !assistant.aborted
              && assistant.blocks.is_empty()
              && !assistant.has_tool_calls
  )
}

pub(super) fn provider_error(message: &eukhe_types::ai::AssistantMessage) -> &str {
  message
    .error_message
    .as_deref()
    .filter(|text| !text.is_empty())
    .unwrap_or("Unknown error")
}

#[must_use]
pub fn assistant_error_row(
  message: &eukhe_types::ai::AssistantMessage,
  tool_calls: &[(String, String, Value)],
) -> Option<AssistantErrorRow> {
  match message.stop_reason {
    StopReason::Aborted => Some(AssistantErrorRow {
      text: message
        .error_message
        .as_deref()
        .filter(|text| !text.is_empty() && *text != "Request was aborted")
        .unwrap_or("Operation aborted")
        .to_string(),
      aborted: true,
    }),
    StopReason::Error if tool_calls.is_empty() => Some(AssistantErrorRow {
      text: format!("Error: {}", provider_error(message)),
      aborted: false,
    }),
    StopReason::Error | StopReason::Stop | StopReason::Length | StopReason::ToolUse => None,
  }
}

#[must_use]
pub fn assistant_value_to_entries(message: &eukhe_types::ai::AssistantMessage) -> Vec<ChatEntry> {
  let (blocks, tool_calls) = assistant_message_parts(message);
  let error = assistant_error_row(message, &tool_calls);
  let mut entries = Vec::new();
  if !blocks.is_empty() || error.is_some() {
    entries.push(ChatEntry::Assistant(Box::new(AssistantMessage {
      blocks,
      has_tool_calls: !tool_calls.is_empty(),
      streaming: false,
      aborted: error.as_ref().is_some_and(|row| row.aborted),
      error: error.map(|row| row.text),
    })));
  }
  for (id, name, args) in tool_calls {
    entries.push(ChatEntry::Tool(Box::new(ToolCallCard {
      id,
      name: crate::transcript::tool_card::ToolName::from(name),
      args,
      run: ToolRun::Queued,
    })));
  }
  entries
}

#[must_use]
pub fn assistant_message_parts(
  message: &eukhe_types::ai::AssistantMessage,
) -> (Vec<MessageBlock>, Vec<(String, String, Value)>) {
  let mut blocks = Vec::new();
  let mut tool_calls = Vec::new();
  for block in &message.content {
    match block {
      AssistantContentBlock::Thinking(thinking) => {
        if !thinking.thinking.trim().is_empty() {
          blocks.push(MessageBlock::Thinking(thinking.thinking.to_string()));
        }
      }
      AssistantContentBlock::Text(text) => {
        if !text.text.trim().is_empty() {
          blocks.push(MessageBlock::Text(text.text.to_string()));
        }
      }
      AssistantContentBlock::ToolCall(call) => tool_calls.push((
        call.id.clone(),
        call.name.clone(),
        Value::Object(call.arguments.clone()),
      )),
    }
  }
  (blocks, tool_calls)
}

use crate::status::turn_usage::TurnUsage;
use crate::transcript::chat::{AssistantMessage, ChatEntry, MessageBlock, ToolCallCard};
use crate::transcript::tool_card::ToolRun;
use eukhe_types::daemon::{
  DaemonEventCursor, DaemonReplayInfo, DaemonSessionSnapshot, SessionActionSnapshot,
};
use eukhe_types::session::AgentMessage;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachData {
  pub active_session_id: String,
  pub snapshot: DaemonSessionSnapshot,
  #[serde(default)]
  pub replay: Option<DaemonReplayInfo>,
  #[serde(default)]
  pub last_event_sequence: Option<u64>,
  #[serde(default)]
  pub last_event_cursor: Option<DaemonEventCursor>,
  #[serde(default)]
  pub client: Option<AttachClient>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachClient {
  pub id: String,
  #[serde(default)]
  pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Reconstructed {
  pub chat: Vec<ChatEntry>,
  pub model_id: Option<String>,
  pub model_provider: Option<String>,
  pub thinking_suffix: Option<String>,
  pub context_usage: Option<crate::status::chrome::ContextUsage>,
  pub budget: Option<eukhe_types::budget::BudgetReport>,
  pub session_name: Option<String>,
  pub session_id: String,
  pub event_generation: String,
  pub unknown_effects: Vec<eukhe_types::effects::UnknownEffect>,
  pub loop_status: Option<eukhe_types::loop_mode::LoopStatus>,
  pub acceptance: Option<eukhe_types::acceptance::AcceptanceState>,
  pub last_event_sequence: u64,
  pub cursor_present: bool,
  pub queued: crate::transcript::queued::QueuedMessages,
  pub last_user_prompt_ms: Option<u64>,
  pub service_tier: Option<String>,
  pub run_open: bool,
  pub compacting: bool,
  pub turn_running: bool,
  pub open_message: Option<usize>,
  pub turn_usage: TurnUsage,
}

impl Reconstructed {
  pub fn push_message(&mut self, message: &AgentMessage) {
    if let Some(result) = tool_result_message_view(message) {
      if let Some(view) = apply_tool_result(&mut self.chat, result) {
        self.chat.push(ChatEntry::Tool(Box::new(
          crate::transcript::chat::ToolCallCard {
            id: view.id,
            name: crate::transcript::tool_card::ToolName::from(view.name),
            args: serde_json::Value::Null,
            run: ToolRun::Settled {
              started_at: None,
              ended_at: std::time::Instant::now(),
              result: view.view,
            },
          },
        )));
      }
      return;
    }
    self.chat.extend(message_value_to_entries(message));
  }
}

struct ToolResultReplay {
  tool_call_id: String,
  tool_name: String,
  view: crate::transcript::chat::ToolResultView,
}

fn tool_result_message_view(message: &AgentMessage) -> Option<ToolResultReplay> {
  let AgentMessage::ToolResult(result) = message else {
    return None;
  };
  Some(ToolResultReplay {
    tool_call_id: result.tool_call_id.clone(),
    tool_name: result.tool_name.clone(),
    view: crate::transcript::chat::ToolResultView {
      content: result
        .content
        .iter()
        .map(crate::transcript::tool_card::content_block_value)
        .collect(),
      details: crate::transcript::tool_card::card_details(
        &result.tool_name,
        result.details.as_ref(),
      ),
      is_error: result.is_error,
    },
  })
}

fn apply_tool_result(chat: &mut [ChatEntry], result: ToolResultReplay) -> Option<OrphanResult> {
  let ToolResultReplay {
    tool_call_id,
    tool_name,
    view,
  } = result;
  for entry in chat.iter_mut() {
    if let ChatEntry::Tool(card) = entry {
      if card.id == tool_call_id && card.result().is_none() {
        let now = std::time::Instant::now();
        let taken = std::mem::take(&mut **card);
        **card = taken.start(now).apply_result(view, false, now);
        return None;
      }
    }
  }
  Some(OrphanResult {
    id: tool_call_id,
    name: tool_name,
    view,
  })
}

struct OrphanResult {
  id: String,
  name: String,
  view: crate::transcript::chat::ToolResultView,
}

fn order_messages_for_transcript(messages: &[AgentMessage]) -> Vec<&AgentMessage> {
  let Some((summary_index, summary)) =
    messages
      .iter()
      .enumerate()
      .find_map(|(index, message)| match message {
        AgentMessage::CompactionSummary(summary) => Some((index, summary)),
        AgentMessage::User(_)
        | AgentMessage::Assistant(_)
        | AgentMessage::ToolResult(_)
        | AgentMessage::BashExecution(_)
        | AgentMessage::Custom(_)
        | AgentMessage::BranchSummary(_) => None,
      })
  else {
    return messages.iter().collect();
  };
  let mut rest: Vec<&AgentMessage> = messages
    .iter()
    .enumerate()
    .filter(|(index, _)| *index != summary_index)
    .map(|(_, message)| message)
    .collect();
  let boundary = if let Some(retained) = summary.retained_message_count {
    usize::try_from(retained).unwrap_or(usize::MAX)
  } else {
    rest
      .iter()
      .filter(|message| message.timestamp() < summary.timestamp)
      .count()
  }
  .min(rest.len());
  rest.insert(boundary, &messages[summary_index]);
  rest
}

#[must_use]
pub fn transcript_to_entries(messages: &[AgentMessage]) -> Vec<ChatEntry> {
  fold_transcript(messages, TurnTail::Running)
}

#[must_use]
pub fn fold_transcript(messages: &[AgentMessage], tail: TurnTail<'_>) -> Vec<ChatEntry> {
  fold_turns(messages, tail).0
}

fn fold_turns(messages: &[AgentMessage], tail: TurnTail<'_>) -> (Vec<ChatEntry>, TurnUsage) {
  let partial = match (tail, messages.last()) {
    (TurnTail::Running, Some(AgentMessage::Assistant(assistant))) if assistant.timing.is_none() => {
      Some(assistant)
    }
    _ => None,
  };
  let ordered = order_messages_for_transcript(messages);
  let mut chat: Vec<ChatEntry> = Vec::new();
  let mut card_index: HashMap<String, Vec<usize>> = HashMap::new();
  let mut superseded: std::collections::HashSet<usize> = std::collections::HashSet::new();
  let mut turn: Option<TurnFold> = None;
  for message in ordered {
    if let Some(result) = tool_result_message_view(message) {
      let pending = last_pending(
        &chat,
        card_index.get(&result.tool_call_id).map(Vec::as_slice),
      );
      let index = if let Some(index) = pending {
        settle(&mut chat[index], result.view);
        index
      } else {
        chat.push(orphan_card(result));
        chat.len() - 1
      };
      if let (Some(turn), Some(ChatEntry::Tool(card))) = (turn.as_mut(), chat.get(index)) {
        if crate::transcript::tool_card::marks_failed(card) {
          turn.tool_failed();
        }
      }
      continue;
    }
    match message {
      AgentMessage::User(_) => {
        let carried = match turn.take() {
          Some(ended) => {
            let (rows, carried) = ended.end(TurnBoundary::NextPrompt);
            chat.extend(rows);
            carried
          }
          None => TurnUsage::default(),
        };
        turn = Some(TurnFold::carrying(carried));
      }
      AgentMessage::Assistant(assistant) => {
        if let Some(turn) = turn.as_mut() {
          turn.assistant(
            assistant,
            !partial.is_some_and(|partial| std::ptr::eq(partial, assistant)),
          );
        }
      }
      AgentMessage::Custom(custom)
        if eukhe_types::custom_type::CustomType::parse(&custom.custom_type)
          == eukhe_types::custom_type::CustomType::ProviderRetryOutcome =>
      {
        if let Some(turn) = turn.as_mut() {
          turn.outcome();
        }
        collapse_retry_episode(&mut chat, &mut superseded);
      }
      AgentMessage::Custom(_)
      | AgentMessage::ToolResult(_)
      | AgentMessage::BashExecution(_)
      | AgentMessage::BranchSummary(_)
      | AgentMessage::CompactionSummary(_) => {}
    }
    let first_new = chat.len();
    chat.extend(message_value_to_entries(message));
    for (offset, entry) in chat[first_new..].iter().enumerate() {
      if let ChatEntry::Tool(card) = entry {
        card_index
          .entry(card.id.clone())
          .or_default()
          .push(first_new + offset);
      }
    }
  }
  let open = match (tail, turn) {
    (TurnTail::Ended(run_limit), Some(ended)) => {
      chat.extend(ended.end(TurnBoundary::RunEnded(run_limit)).0);
      TurnUsage::default()
    }
    (TurnTail::Running, Some(open)) => open.usage(),
    (_, None) => TurnUsage::default(),
  };
  if superseded.is_empty() {
    return (chat, open);
  }
  let chat = chat
    .into_iter()
    .enumerate()
    .filter(|(index, _)| !superseded.contains(index))
    .map(|(_, entry)| entry)
    .collect();
  (chat, open)
}

fn collapse_retry_episode(
  chat: &mut Vec<ChatEntry>,
  superseded: &mut std::collections::HashSet<usize>,
) {
  while chat.last().is_some_and(is_superseded_attempt_row) {
    chat.pop();
  }
  superseded.retain(|index| *index < chat.len());
  let Some(ending) = chat.iter().enumerate().rposition(|(index, entry)| {
    !superseded.contains(&index) && matches!(entry, ChatEntry::Assistant(_))
  }) else {
    return;
  };
  if let Some(ChatEntry::Assistant(reply)) = chat.get_mut(ending) {
    reply.drop_error_after_streaming();
  }
  let mut at = ending;
  while let Some(previous) = at.checked_sub(1) {
    if !superseded.contains(&previous) && !is_superseded_attempt_row(&chat[previous]) {
      break;
    }
    superseded.insert(previous);
    at = previous;
  }
}

fn last_pending(chat: &[ChatEntry], indices: Option<&[usize]>) -> Option<usize> {
  indices?.iter().rev().copied().find(
    |&index| matches!(chat.get(index), Some(ChatEntry::Tool(card)) if card.result().is_none()),
  )
}

fn settle(entry: &mut ChatEntry, view: crate::transcript::chat::ToolResultView) {
  if let ChatEntry::Tool(card) = entry {
    let now = std::time::Instant::now();
    let taken = std::mem::take(&mut **card);
    **card = taken.start(now).apply_result(view, false, now);
  }
}

fn orphan_card(result: ToolResultReplay) -> ChatEntry {
  let ToolResultReplay {
    tool_call_id,
    tool_name,
    view,
  } = result;
  ChatEntry::Tool(Box::new(crate::transcript::chat::ToolCallCard {
    id: tool_call_id,
    name: crate::transcript::tool_card::ToolName::from(tool_name),
    args: serde_json::Value::Null,
    run: ToolRun::Settled {
      started_at: None,
      ended_at: std::time::Instant::now(),
      result: view,
    },
  }))
}

pub(crate) fn state_session_id(state: &Value) -> &str {
  state
    .get("sessionId")
    .and_then(Value::as_str)
    .unwrap_or_default()
}

/// # Errors
pub fn reconstruct(attach: &AttachData) -> Result<Reconstructed, serde_json::Error> {
  let snapshot = &attach.snapshot;
  let flag = |name: &str| {
    snapshot
      .state
      .get(name)
      .and_then(Value::as_bool)
      .unwrap_or(false)
  };
  let run_open = flag("isStreaming");
  let compacting = flag("isCompacting");
  let turn_running = run_open
    && snapshot
      .messages
      .iter()
      .rev()
      .find_map(|message| match message {
        AgentMessage::User(_) | AgentMessage::ToolResult(_) => Some(true),
        AgentMessage::Assistant(assistant) => Some(!matches!(
          assistant.stop_reason,
          eukhe_types::ai::StopReason::Stop
            | eukhe_types::ai::StopReason::Length
            | eukhe_types::ai::StopReason::Aborted
        )),
        AgentMessage::BashExecution(_)
        | AgentMessage::Custom(_)
        | AgentMessage::BranchSummary(_)
        | AgentMessage::CompactionSummary(_) => None,
      })
      .unwrap_or(true);
  let (messages, turn_usage) = fold_turns(
    &snapshot.messages,
    if run_open {
      TurnTail::Running
    } else {
      TurnTail::Ended(snapshot.state.get("runLimitError").and_then(Value::as_str))
    },
  );
  let open_message = match snapshot.messages.last() {
    Some(AgentMessage::Assistant(assistant))
      if run_open
        && !matches!(
          assistant.stop_reason,
          eukhe_types::ai::StopReason::Error | eukhe_types::ai::StopReason::Aborted
        )
        && !assistant_message_parts(assistant).0.is_empty() =>
    {
      messages
        .iter()
        .rposition(|entry| matches!(entry, ChatEntry::Assistant(_)))
    }
    _ => None,
  };
  let state = Some(&snapshot.state);
  let (model_id, model_provider) = state
    .and_then(|state| state.get("model"))
    .and_then(model_identity_value)
    .map_or((None, None), |(id, provider)| (Some(id), provider));
  let thinking_suffix = state.and_then(crate::status::chrome::tray_thinking_suffix);
  let context_usage = state
    .and_then(|state| state.get("contextUsage"))
    .and_then(crate::status::chrome::ContextUsage::from_wire);
  let session_name = state
    .and_then(|state| state.get("sessionName"))
    .and_then(Value::as_str)
    .map(str::to_string);
  let session_id = state_session_id(&snapshot.state).to_string();
  let last_event_sequence = snapshot.last_event_sequence;
  let event_generation = attach
    .last_event_cursor
    .as_ref()
    .or(snapshot.last_event_cursor.as_ref())
    .map_or_default(|cursor| cursor.generation.clone());
  let cursor_present = !event_generation.is_empty() && !session_id.is_empty();
  let loop_status = state
    .and_then(|state| state.get("loop"))
    .and_then(|status| eukhe_types::loop_mode::LoopStatus::deserialize(status).ok());
  let acceptance = state
    .and_then(|state| state.get("acceptance"))
    .and_then(|acceptance| eukhe_types::acceptance::AcceptanceState::deserialize(acceptance).ok());
  let queued = if let Some(actions) = state.and_then(|state| state.get("sessionActions")) {
    decoder::queued_messages(&SessionActionSnapshot::deserialize(actions)?)
  } else {
    crate::transcript::queued::QueuedMessages::default()
  };
  let unknown_effects = if let Some(effects) = state.and_then(|state| state.get("unknownEffects")) {
    Vec::<eukhe_types::effects::UnknownEffect>::deserialize(effects)?
  } else {
    Vec::new()
  };

  let service_tier = state
    .and_then(|state| state.get("serviceTier"))
    .and_then(Value::as_str)
    .map(str::to_string);
  let budget = state
    .and_then(|state| state.get("budget"))
    .and_then(|budget| eukhe_types::budget::BudgetReport::deserialize(budget).ok());
  let last_user_prompt_ms = snapshot
    .messages
    .iter()
    .rev()
    .find_map(|message| match message {
      AgentMessage::User(user) => Some(user.timestamp),
      AgentMessage::Assistant(_)
      | AgentMessage::ToolResult(_)
      | AgentMessage::BashExecution(_)
      | AgentMessage::Custom(_)
      | AgentMessage::BranchSummary(_)
      | AgentMessage::CompactionSummary(_) => None,
    });
  Ok(Reconstructed {
    chat: messages,
    model_id,
    model_provider,
    thinking_suffix,
    context_usage,
    budget,
    session_name,
    session_id,
    event_generation,
    unknown_effects,
    loop_status,
    acceptance,
    last_event_sequence,
    cursor_present,
    queued,
    service_tier,
    last_user_prompt_ms,
    run_open,
    compacting,
    turn_running,
    open_message,
    turn_usage,
  })
}

fn model_identity_value(model: &Value) -> Option<(String, Option<String>)> {
  match model {
    Value::String(label) => Some((label.clone(), None)),
    Value::Object(map) => {
      let id = map.get("id").and_then(Value::as_str)?;
      let provider = map
        .get("provider")
        .and_then(Value::as_str)
        .map(str::to_string);
      Some((id.to_string(), provider))
    }
    _ => None,
  }
}

/// # Errors
pub fn attach_data_from_response(data: Value) -> anyhow::Result<AttachData> {
  serde_json::from_value(data).map_err(|error| {
    anyhow::anyhow!("the daemon returned an unrecognizable attach result: {error}")
  })
}

pub use decoder::{
  content_text, event_to_update, message_value_to_entries, queued_messages, user_display_text,
  working_message_from_update, RetryStartReason, TurnOutcome, TurnUpdate,
};
mod decoder;

pub use tool_fold::{
  apply_streamed_tool_card, apply_tool_execution_start, assistant_error_row,
  assistant_message_parts, assistant_value_to_entries, is_superseded_attempt_row,
  settle_pending_tool_cards, AssistantErrorRow,
};
mod tool_fold;

pub use turn_end::TurnTail;
pub(crate) use turn_end::{aborted_row, failure_row, no_reply_row, turn_footer};
use turn_end::{TurnBoundary, TurnFold};
mod turn_end;

#[cfg(test)]
mod tests;

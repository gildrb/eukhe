use eukhe_tokens::Tokenizer;
use eukhe_types::ai::{TextContent, UserContent, UserContentBlock, UserMessage};
use eukhe_types::session::AgentMessage;
use std::fmt::Write as _;

use super::utils::{serialize_conversation, SUMMARIZATION_SYSTEM_PROMPT};
use crate::session::context::messages::convert_to_llm;

const SUMMARIZATION_PROMPT: &str = "The messages above are a conversation to summarize. Create a structured context checkpoint summary that another LLM will use to continue the work.\n\nUse this EXACT format:\n\n## Goal\n[What is the user trying to accomplish? Can be multiple items if the session covers different tasks.]\n\n## Constraints & Preferences\n- [Any constraints, preferences, or requirements mentioned by user]\n- [Or \"(none)\" if none were mentioned]\n\n## Progress\n### Done\n- [x] [Completed tasks/changes]\n\n### In Progress\n- [ ] [Current work]\n\n### Blocked\n- [Issues preventing progress, if any]\n\n## Key Decisions\n- **[Decision]**: [Brief rationale]\n\n## Next Steps\n1. [Ordered list of what should happen next]\n\n## Critical Context\n- [Any data, examples, or references needed to continue]\n- [Or \"(none)\" if not applicable]\n\nKeep each section concise. Preserve exact file paths, function names, and error messages.";

const KERNEL_PERSIST_SUMMARY_NOTE: &str = "Note: the Python kernel keeps running after this summary — every Python variable, import, and helper you defined stays available. The cells that defined them won't appear above, so record in the summary any names worth remembering so you reuse them instead of redefining them.";

pub const TURN_PREFIX_SUMMARIZATION_PROMPT: &str = "This is the PREFIX of a turn that was too large to keep. The SUFFIX (recent work) is retained.\n\nSummarize the prefix to provide context for the retained suffix:\n\n## Original Request\n[What did the user ask for in this turn?]\n\n## Early Progress\n- [Key decisions and work done in the prefix]\n\n## Context for Suffix\n- [Information needed to understand the retained recent work]\n\nBe concise. Focus on what's needed to understand the kept suffix.";

const UPDATE_SUMMARIZATION_PROMPT: &str = "The messages above are NEW conversation messages to incorporate into the existing summary provided in <previous-summary> tags.\n\nUpdate the existing structured summary with new information. RULES:\n- PRESERVE all existing information from the previous summary\n- ADD new progress, decisions, and context from the new messages\n- UPDATE the Progress section: move items from \"In Progress\" to \"Done\" when completed\n- UPDATE \"Next Steps\" based on what was accomplished\n- PRESERVE exact file paths, function names, and error messages\n- If something is no longer relevant, you may remove it\n\nUse this EXACT format:\n\n## Goal\n[Preserve existing goals, add new ones if the task expanded]\n\n## Constraints & Preferences\n- [Preserve existing, add new ones discovered]\n\n## Progress\n### Done\n- [x] [Include previously done items AND newly completed items]\n\n### In Progress\n- [ ] [Current work - update based on progress]\n\n### Blocked\n- [Current blockers - remove if resolved]\n\n## Key Decisions\n- **[Decision]**: [Brief rationale] (preserve all previous, add new)\n\n## Next Steps\n1. [Update based on current state]\n\n## Critical Context\n- [Preserve important context, add new if needed]\n\nKeep each section concise. Preserve exact file paths, function names, and error messages.";

#[must_use]
pub fn build_summarization_prompt(
  custom_instructions: Option<&str>,
  previous_summary: Option<&str>,
) -> String {
  let mut base = if previous_summary.is_some() {
    UPDATE_SUMMARIZATION_PROMPT
  } else {
    SUMMARIZATION_PROMPT
  }
  .to_string();
  if let Some(custom_instructions) = custom_instructions {
    let _ = write!(base,
            "\n\n<user-instructions>\nThe user provided these instructions for this summary. Follow them with high priority while keeping the section format above: emphasize what they ask to focus on, and preserve verbatim anything they ask to remember.\n{custom_instructions}\n</user-instructions>"
        );
  }
  format!("{base}\n\n{KERNEL_PERSIST_SUMMARY_NOTE}")
}

#[must_use]
pub fn build_summarization_request(
  messages: &[AgentMessage],
  custom_instructions: Option<&str>,
  previous_summary: Option<&str>,
  recent_state_anchor: Option<&str>,
  #[allow(unused_variables)] reserve_tokens: u64,
) -> Vec<AgentMessage> {
  let llm_messages = convert_to_llm(messages);
  let conversation_text = serialize_conversation(&llm_messages);
  build_summarization_request_for_text(
    &conversation_text,
    custom_instructions,
    previous_summary,
    recent_state_anchor,
  )
}

#[must_use]
pub(crate) fn build_summarization_request_for_text(
  conversation_text: &str,
  custom_instructions: Option<&str>,
  previous_summary: Option<&str>,
  recent_state_anchor: Option<&str>,
) -> Vec<AgentMessage> {
  let mut prompt_text = format!("<conversation>\n{conversation_text}\n</conversation>\n\n");
  if let Some(previous_summary) = previous_summary {
    let _ = write!(
      prompt_text,
      "<previous-summary>\n{previous_summary}\n</previous-summary>\n\n"
    );
  }
  if let Some(recent_state_anchor) = recent_state_anchor {
    let _ = write!(
            prompt_text,
            "<recent-state-anchor>\nNewest assistant message that stays retained below the summary. The conversation to summarize is older than this anchor; the retained messages below are authoritative, so treat this anchor, not the conversation above, as the current state.\n\n{recent_state_anchor}\n</recent-state-anchor>\n\n"
        );
  }
  prompt_text.push_str(&build_summarization_prompt(
    custom_instructions,
    previous_summary,
  ));
  user_request(prompt_text)
}

fn user_request(prompt_text: String) -> Vec<AgentMessage> {
  vec![AgentMessage::User(UserMessage {
    content: UserContent::Blocks(vec![UserContentBlock::Text(TextContent {
      text: prompt_text.into(),
      text_signature: None,
      rest: serde_json::Map::default(),
      cache_breakpoint: None,
    })]),
    timestamp: 0,
    rest: serde_json::Map::default(),
  })]
}

#[must_use]
pub fn build_turn_prefix_request(messages: &[AgentMessage]) -> Vec<AgentMessage> {
  let llm_messages = convert_to_llm(messages);
  let conversation_text = serialize_conversation(&llm_messages);
  let prompt_text = format!(
    "<conversation>\n{conversation_text}\n</conversation>\n\n{TURN_PREFIX_SUMMARIZATION_PROMPT}"
  );
  user_request(prompt_text)
}

pub(crate) fn history_summary_completion_budget(reserve_tokens: u64) -> u64 {
  reserve_tokens.saturating_mul(4) / 5
}

pub(crate) fn turn_prefix_summary_completion_budget(reserve_tokens: u64) -> u64 {
  reserve_tokens / 2
}

const DEFAULT_SUMMARY_INPUT_WINDOW: u64 = 200_000;

const MIN_SUMMARY_INPUT_TOKENS: u64 = 16_384;

const MAX_SUMMARY_TOKENS: u64 = 16_384;

fn summary_input_window(context_window: u64) -> u64 {
  if context_window > 0 {
    context_window
  } else {
    DEFAULT_SUMMARY_INPUT_WINDOW
  }
}

pub(crate) fn min_summary_input_tokens(context_window: u64) -> u64 {
  MIN_SUMMARY_INPUT_TOKENS.min((summary_input_window(context_window) / 8).max(1_024))
}

pub(crate) fn summary_input_budget_tokens(context_window: u64, max_tokens: u64) -> u64 {
  let window = summary_input_window(context_window);
  (window.saturating_mul(4) / 5)
    .saturating_sub(max_tokens)
    .saturating_sub(MAX_SUMMARY_TOKENS)
    .max(min_summary_input_tokens(context_window))
}

pub(crate) fn clamp_conversation_to_budget(
  mut text: String,
  budget_tokens: u64,
  tokens: u64,
) -> String {
  if tokens <= budget_tokens {
    return text;
  }
  let length = text.encode_utf16().count() as u64;
  let keep =
    u64::try_from(u128::from(length) * u128::from(budget_tokens) * 95 / (u128::from(tokens) * 100))
      .unwrap_or(u64::MAX)
      .max(1_024);
  if keep >= length {
    return text;
  }
  let mut units = 0u64;
  let cut = text
    .char_indices()
    .find(|(_, character)| {
      units += character.len_utf16() as u64;
      units > keep
    })
    .map_or(text.len(), |(index, _)| index);
  text.truncate(cut);
  let _ = write!(
    text,
    "\n\n[... {} more characters truncated]",
    length - keep
  );
  text
}

pub(crate) fn plan_summary_windows(
  messages: Vec<AgentMessage>,
  tokenizer: &Tokenizer,
  budget_tokens: u64,
) -> Vec<Vec<AgentMessage>> {
  let mut windows = Vec::new();
  let mut current: Vec<AgentMessage> = Vec::new();
  let mut current_tokens = 0u64;
  for message in messages {
    let tokens = tokenizer.count_text(&serialize_conversation(std::slice::from_ref(&message)));
    if current_tokens > 0 && current_tokens + tokens > budget_tokens {
      windows.push(std::mem::take(&mut current));
      current_tokens = 0;
    }
    current.push(message);
    current_tokens += tokens;
  }
  if !current.is_empty() {
    windows.push(current);
  }
  windows
}

pub(crate) fn summarizer_request_tokens(tokenizer: &Tokenizer, request: &[AgentMessage]) -> u64 {
  request
    .iter()
    .map(|message| match message {
      AgentMessage::User(user) => tokenizer.count_text(&user.content.text()),
      AgentMessage::Assistant(_)
      | AgentMessage::Custom(_)
      | AgentMessage::ToolResult(_)
      | AgentMessage::BashExecution(_)
      | AgentMessage::BranchSummary(_)
      | AgentMessage::CompactionSummary(_) => 0,
    })
    .sum()
}

#[expect(
  clippy::too_many_arguments,
  reason = "the summary request's inputs, as the wire builders take them, and the counting model"
)]
pub fn summary_request_tokens(
  tokenizer: &Tokenizer,
  history: &[AgentMessage],
  turn_prefix: &[AgentMessage],
  is_split_turn: bool,
  previous_summary: Option<&str>,
  recent_state_anchor: Option<&str>,
  custom_instructions: Option<&str>,
  reserve_tokens: u64,
) -> u64 {
  let system_prompt_tokens = tokenizer.count_text(SUMMARIZATION_SYSTEM_PROMPT);
  let mut required = 0u64;
  let issues_history_call = !history.is_empty() || !is_split_turn || turn_prefix.is_empty();
  if issues_history_call {
    let request = build_summarization_request(
      history,
      custom_instructions,
      previous_summary,
      recent_state_anchor,
      reserve_tokens,
    );
    required = required.max(
      system_prompt_tokens
        + summarizer_request_tokens(tokenizer, &request)
        + history_summary_completion_budget(reserve_tokens),
    );
  }
  if !turn_prefix.is_empty() {
    let request = build_turn_prefix_request(turn_prefix);
    required = required.max(
      system_prompt_tokens
        + summarizer_request_tokens(tokenizer, &request)
        + turn_prefix_summary_completion_budget(reserve_tokens),
    );
  }
  required
}

#[cfg(test)]
#[path = "summary_request_tests.rs"]
mod tests;

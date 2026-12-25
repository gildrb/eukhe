use eukhe_tokens::Tokenizer;
use eukhe_types::ai::{TextContent, UserContent, UserContentBlock, UserMessage};
use eukhe_types::session::AgentMessage;
use std::fmt::Write as _;

use super::utils::{serialize_conversation, SUMMARIZATION_SYSTEM_PROMPT};
use crate::durable::messages::convert_to_llm;

const SUMMARIZATION_PROMPT: &str = "The messages above are a conversation to summarize. Create a structured context checkpoint summary that another LLM will use to continue the work.\n\nUse this EXACT format:\n\n## Goal\n[What is the user trying to accomplish? Can be multiple items if the session covers different tasks.]\n\n## Constraints & Preferences\n- [Any constraints, preferences, or requirements mentioned by user]\n- [Or \"(none)\" if none were mentioned]\n\n## Progress\n### Done\n- [x] [Completed tasks/changes]\n\n### In Progress\n- [ ] [Current work]\n\n### Blocked\n- [Issues preventing progress, if any]\n\n## Key Decisions\n- **[Decision]**: [Brief rationale]\n\n## Next Steps\n1. [Ordered list of what should happen next]\n\n## Critical Context\n- [Any data, examples, or references needed to continue]\n- [Or \"(none)\" if not applicable]\n\nKeep each section concise. Preserve exact file paths, function names, and error messages.";

const KERNEL_PERSIST_SUMMARY_NOTE: &str = "Note: the Python kernel keeps running after this summary — every Python variable, import, and helper you defined stays available. The cells that defined them won't appear above, so record in the summary any names worth remembering so you reuse them instead of redefining them.";

/// The turn-prefix summarizer instruction (TS `TURN_PREFIX_SUMMARIZATION_PROMPT`):
/// a split turn keeps its suffix, and this prompt summarizes the cut turn's
/// prefix for the retained recent work.
pub const TURN_PREFIX_SUMMARIZATION_PROMPT: &str = "This is the PREFIX of a turn that was too large to keep. The SUFFIX (recent work) is retained.\n\nSummarize the prefix to provide context for the retained suffix:\n\n## Original Request\n[What did the user ask for in this turn?]\n\n## Early Progress\n- [Key decisions and work done in the prefix]\n\n## Context for Suffix\n- [Information needed to understand the retained recent work]\n\nBe concise. Focus on what's needed to understand the kept suffix.";

const UPDATE_SUMMARIZATION_PROMPT: &str = "The messages above are NEW conversation messages to incorporate into the existing summary provided in <previous-summary> tags.\n\nUpdate the existing structured summary with new information. RULES:\n- PRESERVE all existing information from the previous summary\n- ADD new progress, decisions, and context from the new messages\n- UPDATE the Progress section: move items from \"In Progress\" to \"Done\" when completed\n- UPDATE \"Next Steps\" based on what was accomplished\n- PRESERVE exact file paths, function names, and error messages\n- If something is no longer relevant, you may remove it\n\nUse this EXACT format:\n\n## Goal\n[Preserve existing goals, add new ones if the task expanded]\n\n## Constraints & Preferences\n- [Preserve existing, add new ones discovered]\n\n## Progress\n### Done\n- [x] [Include previously done items AND newly completed items]\n\n### In Progress\n- [ ] [Current work - update based on progress]\n\n### Blocked\n- [Current blockers - remove if resolved]\n\n## Key Decisions\n- **[Decision]**: [Brief rationale] (preserve all previous, add new)\n\n## Next Steps\n1. [Update based on current state]\n\n## Critical Context\n- [Preserve important context, add new if needed]\n\nKeep each section concise. Preserve exact file paths, function names, and error messages.";

/// The instruction part of the summarization prompt (initial or update
/// template, user instructions, kernel persistence note).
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

/// Assemble the summarization messages for the conversation slice.
/// `recent_state_anchor` (TS #2385) is the newest retained assistant text:
/// it rides the request as a `<recent-state-anchor>` block after the
/// previous summary, marking the retained tail — not the summarized
/// conversation above — as the current state, so the update summary cannot
/// lag behind the kept tail. The turn-prefix request never carries one
/// (its slice is summarized away).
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

/// [`build_summarization_request`] over an already serialized
/// conversation (one summary window).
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

/// The turn-prefix summarization request (TS `generateTurnPrefixSummary`):
/// the serialized prefix conversation under the turn-prefix instruction —
/// no custom instructions, no previous summary, no kernel note.
#[must_use]
pub fn build_turn_prefix_request(messages: &[AgentMessage]) -> Vec<AgentMessage> {
  let llm_messages = convert_to_llm(messages);
  let conversation_text = serialize_conversation(&llm_messages);
  let prompt_text = format!(
    "<conversation>\n{conversation_text}\n</conversation>\n\n{TURN_PREFIX_SUMMARIZATION_PROMPT}"
  );
  user_request(prompt_text)
}

/// The history summary's completion budget (TS `generateSummary`:
/// `Math.floor(0.8 * reserveTokens)`): multiply before dividing so
/// sub-5 budgets round toward the true floor instead of collapsing to
/// zero (`/ 5 * 4` truncates first and yields 0 for reserves 1–4, and
/// 4 for 9 where the TS floor is 7).
pub(crate) fn history_summary_completion_budget(reserve_tokens: u64) -> u64 {
  reserve_tokens.saturating_mul(4) / 5
}

/// The split-turn prefix summary's completion budget (TS
/// `generateTurnPrefixSummary`: `Math.floor(0.5 * reserveTokens)`).
pub(crate) fn turn_prefix_summary_completion_budget(reserve_tokens: u64) -> u64 {
  reserve_tokens / 2
}

/// The summarizer window of a model whose catalog entry carries no usable
/// context window.
const DEFAULT_SUMMARY_INPUT_WINDOW: u64 = 200_000;

/// The floor of one summarization window, so a tiny model still makes
/// progress.
const MIN_SUMMARY_INPUT_TOKENS: u64 = 16_384;

/// The most a summary may emit (the default summary reserve).
const MAX_SUMMARY_TOKENS: u64 = 16_384;

fn summary_input_window(context_window: u64) -> u64 {
  if context_window > 0 {
    context_window
  } else {
    DEFAULT_SUMMARY_INPUT_WINDOW
  }
}

/// The smallest summarization window worth planning for a model of
/// `context_window` tokens; below it, overflow recovery gives up.
pub(crate) fn min_summary_input_tokens(context_window: u64) -> u64 {
  MIN_SUMMARY_INPUT_TOKENS.min((summary_input_window(context_window) / 8).max(1_024))
}

/// The conversation input of ONE summarization call: the summarizer's
/// window, discounted to 0.8 because the provider's tokenizer disagrees
/// with the local count by a few percent, minus the summary it emits
/// (`max_tokens`) and the previous summary and prompt it carries.
pub(crate) fn summary_input_budget_tokens(context_window: u64, max_tokens: u64) -> u64 {
  let window = summary_input_window(context_window);
  (window.saturating_mul(4) / 5)
    .saturating_sub(max_tokens)
    .saturating_sub(MAX_SUMMARY_TOKENS)
    .max(min_summary_input_tokens(context_window))
}

/// Clamp one serialized window of `tokens` counted tokens to
/// `budget_tokens`: only a single message
/// above the budget (an oversized paste) gets here, and the alternative is
/// a summarizer rejection no retry can clear, which strands the session
/// with a full window. Lengths count UTF-16 code units like the TS slice;
/// the cut never splits a character.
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

/// Partition `messages` (already converted for the model) into windows
/// whose serializations each fit `budget_tokens` under the summarizer
/// model's `tokenizer`, splitting on message boundaries; a single message
/// above the budget is a window of its own.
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

/// The tokens the summarizer request text occupies under the summarizer
/// model's `tokenizer`: the request is user text only.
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

/// The context window the compaction's summary calls need (TS #2411's
/// `estimateSummaryRequestTokens`), counted with the summarizer model's
/// `tokenizer`: the exact request bodies through the same builders as the
/// wire calls ([`build_summarization_request`],
/// [`build_turn_prefix_request`]), the shared system prompt, and each
/// call's completion budget — the largest slice wins, because routing must
/// fit every request the compaction will issue. `history` and
/// `turn_prefix` are the messages the run will summarize (the compaction
/// run's slices). `recent_state_anchor` mirrors the anchor block the
/// history wire request always carries when the kept tail has assistant
/// text (TS follow-up 771611b14): a count without it would accept an
/// auxiliary model whose window fits the smaller size while the real
/// request goes over-limit.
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

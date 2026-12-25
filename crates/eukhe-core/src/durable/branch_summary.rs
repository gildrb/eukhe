use std::collections::HashSet;

use eukhe_tokens::{MessageParts, Tokenizer};
use eukhe_types::session::{AgentMessage, CompactionSummaryMessage, FileEntry};

use crate::durable::compaction::summary_request::summarizer_request_tokens;
use crate::durable::compaction::utils::{
  compute_file_lists, extract_file_ops_from_message, format_file_operations,
  serialize_conversation, FileOperations, SUMMARIZATION_SYSTEM_PROMPT,
};
use crate::durable::messages::{convert_to_llm, BRANCH_SUMMARY_PREFIX, BRANCH_SUMMARY_SUFFIX};

/// Details stored on a branch summary entry.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummaryDetails {
  pub read_files: Vec<String>,
  pub modified_files: Vec<String>,
}

/// The result of generating a branch summary.
#[derive(Debug, Default, Clone)]
pub struct BranchSummaryResult {
  pub summary: Option<String>,
  pub read_files: Vec<String>,
  pub modified_files: Vec<String>,
  pub aborted: bool,
  pub error: Option<String>,
  pub usage: Option<eukhe_types::ai::Usage>,
  /// The model that served the summary call (TS #2411's routed
  /// auxiliary model, or the session model when no auxiliary is
  /// configured): the caller persists it on the entry so the per-model
  /// cost fold bills the spend on the model that billed it, not the
  /// branch's `model_change` timeline.
  pub model: Option<(String, String)>,
}

/// Prepared summarization inputs.
#[derive(Debug, Default)]
pub struct BranchPreparation {
  pub messages: Vec<AgentMessage>,
  pub file_ops: FileOperations,
  pub total_tokens: u64,
}

/// Entry-path info between two tree positions.
#[derive(Debug, Default)]
pub struct CollectEntriesResult {
  pub entries: Vec<FileEntry>,
  pub common_ancestor_id: Option<String>,
}

fn parent_path(entries: &[FileEntry], leaf_id: &str) -> Vec<String> {
  let mut path = Vec::new();
  let mut current = Some(leaf_id.to_string());
  while let Some(id) = current {
    let Some(entry) = entries.iter().find(|entry| entry.id() == Some(id.as_str())) else {
      break;
    };
    current = entry.parent_id().map(str::to_owned);
    path.push(id);
  }
  path
}

/// Entries to summarize when navigating old-leaf -> target: the old path back
/// to (excluding) the common ancestor with the target path.
pub fn collect_entries_for_branch_summary(
  entries: &[FileEntry],
  old_leaf_id: Option<&str>,
  target_id: &str,
) -> CollectEntriesResult {
  let Some(old_leaf_id) = old_leaf_id else {
    return CollectEntriesResult::default();
  };
  let old_path: HashSet<String> = parent_path(entries, old_leaf_id).into_iter().collect();
  let target_path = parent_path(entries, target_id);
  let common_ancestor_id = target_path
    .iter()
    .rev()
    .find(|id| old_path.contains(*id))
    .cloned();
  let mut collected: Vec<FileEntry> = Vec::new();
  let mut current = Some(old_leaf_id.to_string());
  while let Some(id) = current {
    if Some(&id) == common_ancestor_id.as_ref() {
      break;
    }
    let Some(entry) = entries
      .iter()
      .find(|entry| entry.id() == Some(id.as_str()))
      .cloned()
    else {
      break;
    };
    current = entry.parent_id().map(str::to_owned);
    collected.push(entry);
  }
  collected.reverse();
  CollectEntriesResult {
    entries: collected,
    common_ancestor_id,
  }
}

/// The message an entry contributes to summarizer input (compaction entries
/// become their summary message; bookkeeping entries contribute nothing).
fn get_message_from_entry(entry: &FileEntry) -> Option<AgentMessage> {
  match entry {
    FileEntry::Message { message, .. } => match message {
      // Tool results stay attached to their assistant tool call.
      AgentMessage::ToolResult(_) => None,
      _ => Some(message.clone()),
    },
    FileEntry::CustomMessage { payload, .. } => {
      Some(AgentMessage::Custom(eukhe_types::session::CustomMessage {
        custom_type: payload.custom_type.clone(),
        content: payload.content.clone(),
        display: payload.display,
        details: payload.details.clone(),
        timestamp: crate::session::timestamp_to_millis(entry.timestamp()),
        rest: serde_json::Map::default(),
      }))
    }
    FileEntry::BranchSummary { payload, .. } => Some(AgentMessage::BranchSummary(
      eukhe_types::session::BranchSummaryMessage {
        summary: payload.summary.clone(),
        from_id: payload.from_id.clone(),
        timestamp: crate::session::timestamp_to_millis(entry.timestamp()),
      },
    )),
    FileEntry::Compaction { payload, .. } => {
      Some(AgentMessage::CompactionSummary(CompactionSummaryMessage {
        summary: payload.summary.clone(),
        tokens_before: payload.tokens_before,
        retained_message_count: None,
        custom_instructions: payload.custom_instructions.clone(),
        timestamp: crate::session::timestamp_to_millis(entry.timestamp()),
      }))
    }
    _ => None,
  }
}

/// Prepare entries under a token budget, each message counted with the
/// summarizer model's `tokenizer`: newest-to-oldest until the budget is
/// hit. File ops are collected from ALL entries (cumulative tracking).
#[must_use]
pub fn prepare_branch_entries(
  tokenizer: &Tokenizer,
  entries: &[FileEntry],
  token_budget: u64,
) -> BranchPreparation {
  let mut file_ops = FileOperations::default();
  // Cumulative tracking from prior branch summaries (never hooked ones).
  for entry in entries {
    if let FileEntry::BranchSummary { payload, .. } = entry {
      if payload.from_hook != Some(true) {
        if let Some(details) = payload.details.clone() {
          if let Ok(details) = serde_json::from_value::<BranchSummaryDetails>(details) {
            file_ops.read.extend(details.read_files);
            file_ops.edited.extend(details.modified_files);
          }
        }
      }
    }
  }
  let mut messages: Vec<AgentMessage> = Vec::new();
  let mut total_tokens = 0u64;
  for entry in entries.iter().rev() {
    let Some(message) = get_message_from_entry(entry) else {
      continue;
    };
    extract_file_ops_from_message(&message, &mut file_ops);
    let tokens = tokenizer.count_message(&MessageParts::from_agent(&message));
    if token_budget > 0 && total_tokens + tokens > token_budget {
      // Compaction/branch summaries squeeze in under 90% budget.
      let boundary = matches!(
        entry,
        FileEntry::Compaction { .. } | FileEntry::BranchSummary { .. }
      );
      if boundary && total_tokens < token_budget * 9 / 10 {
        messages.insert(0, message);
        total_tokens += tokens;
      }
      break;
    }
    messages.insert(0, message);
    total_tokens += tokens;
  }
  BranchPreparation {
    messages,
    file_ops,
    total_tokens,
  }
}

const BRANCH_SUMMARY_PREAMBLE: &str = "The user explored a different conversation branch before returning here.\nSummary of that exploration:\n\n";

const BRANCH_SUMMARY_PROMPT: &str = "Create a structured summary of this conversation branch for context when returning later.\n\nUse this EXACT format:\n\n## Goal\n[What was the user trying to accomplish in this branch?]\n\n## Constraints & Preferences\n- [Any constraints, preferences, or requirements mentioned]\n- [Or \"(none)\" if none were mentioned]\n\n## Progress\n### Done\n- [x] [Completed tasks/changes]\n\n### In Progress\n- [ ] [Work that was started but not finished]\n\n### Blocked\n- [Issues preventing progress, if any]\n\n## Key Decisions\n- **[Decision]**: [Brief rationale]\n\n## Next Steps\n1. [What should happen next to continue this work]\n\nKeep each section concise. Preserve exact file paths, function names, and error messages.";

/// Build the branch-summary request messages for the model whose
/// `tokenizer` counts the slice.
#[must_use]
pub fn build_branch_summary_request(
  tokenizer: &Tokenizer,
  entries: &[FileEntry],
  token_budget: u64,
  custom_instructions: Option<&str>,
  replace_instructions: bool,
) -> (Vec<AgentMessage>, BranchPreparation) {
  let preparation = prepare_branch_entries(tokenizer, entries, token_budget);
  let messages = if preparation.messages.is_empty() {
    Vec::new()
  } else {
    let llm_messages = convert_to_llm(&preparation.messages);
    let conversation_text = serialize_conversation(&llm_messages);
    let instructions = match (replace_instructions, custom_instructions) {
      (true, Some(custom)) => custom.to_string(),
      (false, Some(custom)) => {
        format!("{BRANCH_SUMMARY_PROMPT}\n\nAdditional focus: {custom}")
      }
      _ => BRANCH_SUMMARY_PROMPT.to_string(),
    };
    let prompt_text =
      format!("<conversation>\n{conversation_text}\n</conversation>\n\n{instructions}");
    vec![AgentMessage::User(eukhe_types::ai::UserMessage {
      content: eukhe_types::ai::UserContent::Text(prompt_text),
      timestamp: 0,
      rest: serde_json::Map::default(),
    })]
  };
  (messages, preparation)
}

/// Assemble the final summary text from a model response.
#[must_use]
pub fn finalize_branch_summary(
  response_text: &str,
  preparation: &BranchPreparation,
) -> BranchSummaryResult {
  let (read_files, modified_files) = compute_file_lists(&preparation.file_ops);
  let mut summary = format!("{BRANCH_SUMMARY_PREAMBLE}{response_text}");
  summary.push_str(&format_file_operations(&read_files, &modified_files));
  BranchSummaryResult {
    summary: Some(summary),
    read_files,
    modified_files,
    aborted: false,
    error: None,
    usage: None,
    model: None,
  }
}

/// The TS default reserve budget (`reserveTokens`).
pub const DEFAULT_BRANCH_RESERVE_TOKENS: u64 = 16_384;

/// The summarizer call cap (TS `maxTokens: 2048`).
pub(crate) const BRANCH_SUMMARY_MAX_TOKENS: u64 = 2048;

/// The context window the branch-summary request needs (TS #2411's
/// `estimateBranchSummaryRequestTokens`), counted with the `tokenizer` of
/// the model asked about, using the same entry-slicing budget and prompt
/// builder as the wire call, so the count cannot drift from the request.
/// `context_window` is the window of the model the session would run the
/// summary on (the fallback): a resolved auxiliary model must hold two
/// things — the request body (the summary call builds: the system prompt,
/// the serialized branch inside its `<conversation>` wrapper, and the
/// completion budget) and the reserve the branch call subtracts from its
/// window — the larger of the two decides whether the model fits. A
/// branch that slices to nothing issues no wire request, but a window at
/// or below the reserve would slice with a non-positive budget that
/// [`prepare_branch_entries`] treats as unlimited, so the empty-slice
/// shape still requires a window above the reserve.
#[must_use]
pub fn branch_summary_request_tokens(
  tokenizer: &Tokenizer,
  entries: &[FileEntry],
  context_window: u64,
  reserve_tokens: u64,
  custom_instructions: Option<&str>,
  replace_instructions: bool,
) -> u64 {
  // Mirrors the summary call: the same budget decides which
  // entries fit.
  let window = if context_window > 0 {
    context_window
  } else {
    128_000
  };
  let token_budget = window.saturating_sub(reserve_tokens);
  let (request, _) = build_branch_summary_request(
    tokenizer,
    entries,
    token_budget,
    custom_instructions,
    replace_instructions,
  );
  if request.is_empty() {
    return reserve_tokens.saturating_add(1);
  }
  let system_prompt_tokens = tokenizer.count_text(SUMMARIZATION_SYSTEM_PROMPT);
  let prompt_tokens = summarizer_request_tokens(tokenizer, &request);
  (system_prompt_tokens + prompt_tokens + BRANCH_SUMMARY_MAX_TOKENS)
    .max(prompt_tokens.saturating_add(reserve_tokens))
}

/// The presentation message users see for a branch summary.
#[must_use]
pub fn branch_summary_presentation(summary: &str) -> String {
  format!("{BRANCH_SUMMARY_PREFIX}{summary}{BRANCH_SUMMARY_SUFFIX}")
}

#[cfg(test)]
#[path = "branch_summary_tests.rs"]
mod tests;

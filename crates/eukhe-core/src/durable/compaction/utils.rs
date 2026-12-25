use std::collections::BTreeSet;
use std::fmt::Write as _;

use eukhe_types::ai::{UserContent, UserContentBlock};
use eukhe_types::session::AgentMessage;

use crate::durable::documents::EDIT_TOOL_NAME;

/// File operations extracted from tool calls and results.
#[derive(Debug, Default, Clone)]
pub struct FileOperations {
  pub read: BTreeSet<String>,
  pub written: BTreeSet<String>,
  pub edited: BTreeSet<String>,
}

/// Maximum files kept per summary block.
const FILE_LIST_MAX_ENTRIES: usize = 200;
/// Maximum combined characters the two file blocks may add to a summary
/// (TS #2385 `FILE_LIST_MAX_COMBINED_CHARS`): repeated compactions merge
/// the lists carried in the previous entry's details, so without a
/// character cap the appended block grows without bound.
const FILE_LIST_MAX_COMBINED_CHARS: usize = 6_000;

#[cfg(test)]
/// Combined characters the two lists occupy (TS `fileListChars`: each
/// path plus its newline in the block).
fn file_list_chars(read_files: &[String], modified_files: &[String]) -> usize {
  read_files
    .iter()
    .chain(modified_files)
    .map(|file| file.chars().count() + 1)
    .sum()
}
/// Maximum characters for a serialized tool result.
const TOOL_RESULT_MAX_CHARS: usize = 2_000;
/// Characters kept from the end of a truncated tool result.
const TOOL_RESULT_TAIL_CHARS: usize = 500;

/// Extract file ops from an assistant `edit` tool call (its section paths).
pub fn extract_file_ops_from_message(message: &AgentMessage, file_ops: &mut FileOperations) {
  let AgentMessage::Assistant(assistant) = message else {
    return;
  };
  for block in &assistant.content {
    let eukhe_types::ai::AssistantContentBlock::ToolCall(call) = block else {
      continue;
    };
    if call.name != EDIT_TOOL_NAME {
      continue;
    }
    let Some(input) = call.arguments.get("input").and_then(|p| p.as_str()) else {
      continue;
    };
    // A payload whose headers do not parse edited nothing.
    if let Ok(paths) = eukhe_docs::section_paths(input) {
      file_ops.edited.extend(paths);
    }
  }
}

/// Final file lists: read-only files and modified files, sorted and
/// capped. Both lists cap at [`FILE_LIST_MAX_ENTRIES`] (sorted, then
/// truncated) and at [`FILE_LIST_MAX_COMBINED_CHARS`] combined characters
/// (TS #2385): read-only entries are the least valuable and drop first,
/// from the alphabetical end; modified entries drop only after the
/// read-only list is empty.
#[must_use]
pub fn compute_file_lists(file_ops: &FileOperations) -> (Vec<String>, Vec<String>) {
  let mut used = 0;
  let mut fits = |path: &&String| {
    used += path.chars().count() + 1;
    used <= FILE_LIST_MAX_COMBINED_CHARS
  };
  let modified_files = file_ops
    .edited
    .union(&file_ops.written)
    .take(FILE_LIST_MAX_ENTRIES)
    .take_while(&mut fits)
    .cloned()
    .collect();
  let read_files = file_ops
    .read
    .iter()
    .filter(|path| !file_ops.edited.contains(*path) && !file_ops.written.contains(*path))
    .take(FILE_LIST_MAX_ENTRIES)
    .take_while(fits)
    .cloned()
    .collect();
  (read_files, modified_files)
}

/// Format file lists as XML tags (empty when no files).
#[must_use]
pub fn format_file_operations(read_files: &[String], modified_files: &[String]) -> String {
  let mut result = String::new();
  for (tag, files) in [
    ("read-files", read_files),
    ("modified-files", modified_files),
  ] {
    if !files.is_empty() {
      let _ = write!(result, "\n\n<{tag}>\n");
      for path in files {
        let _ = writeln!(result, "{path}");
      }
      let _ = write!(result, "</{tag}>");
    }
  }
  result
}

/// Remove `<read-files>`/`<modified-files>` blocks from a stored summary
/// (TS #2385 `stripFileListBlocks`). The blocks are re-appended
/// mechanically after every summarization (`compute_file_lists` +
/// [`format_file_operations`]) and the lists live on in the compaction
/// entry's details; feeding the stale blocks back into the update prompt
/// makes the model re-summarize them, so the lists compound and drift
/// across repeated compactions. Strip them before a previous summary
/// reaches the summarizer — the details plus the fresh append remain the
/// single source of truth. Blocks mid-summary (hook- or handwritten
/// summaries) strip too; the newlines introducing a block strip with it,
/// and an open tag without its close never matched the TS regex, so it
/// stays — and the scan resumes after it so later complete blocks still
/// strip, exactly like the regex's global scan.
#[must_use]
pub fn strip_file_list_blocks(summary: &str) -> String {
  let mut result = String::with_capacity(summary.len());
  let mut rest = summary;
  loop {
    // The earliest open tag wins, mirroring the TS regex's scan.
    let next = ["read-files", "modified-files"]
      .iter()
      .filter_map(|tag| rest.find(&format!("<{tag}>")).map(|pos| (pos, *tag)))
      .min_by_key(|(pos, _)| *pos);
    let Some((pos, tag)) = next else {
      result.push_str(rest);
      break;
    };
    let close = format!("</{tag}>");
    let after_open = pos + tag.len() + 2;
    let Some(close_offset) = rest[after_open..].find(&close) else {
      result.push_str(&rest[..after_open]);
      rest = &rest[after_open..];
      continue;
    };
    let end = after_open + close_offset + close.len();
    // The block's introducing newlines strip with it (the regex's
    // leading `(?:\n*)`).
    let before = &rest[..pos];
    result.push_str(before.trim_end_matches('\n'));
    rest = &rest[end..];
  }
  result.trim_end().to_string()
}

/// Truncate keeping head and tail within the budget, marking the elision.
fn truncate_for_summary(text: &str, max_chars: usize) -> String {
  let char_count = text.chars().count();
  if char_count <= max_chars {
    return text.to_string();
  }
  let chars: Vec<char> = text.chars().collect();
  let marker = format!(
        "[... {char_count} characters truncated; first {max_chars} and last {TOOL_RESULT_TAIL_CHARS} kept ...]",
    );
  let marker_max = marker.chars().count();
  let head_chars = max_chars.saturating_sub(TOOL_RESULT_TAIL_CHARS + marker_max + 4);
  let elided = char_count - head_chars - TOOL_RESULT_TAIL_CHARS;
  let head: String = chars[..head_chars].iter().collect();
  let tail: String = chars[char_count - TOOL_RESULT_TAIL_CHARS..]
    .iter()
    .collect();
  format!("{head}\n\n[... {elided} characters truncated; first {head_chars} and last {TOOL_RESULT_TAIL_CHARS} kept ...]\n\n{tail}")
}

fn block_text(blocks: &[UserContentBlock]) -> String {
  blocks
    .iter()
    .filter_map(UserContentBlock::tagged_text)
    .collect()
}

fn message_line(label: &str, content: &UserContent) -> Option<String> {
  let blocks;
  let text = match content {
    UserContent::Text(text) => text,
    UserContent::Blocks(content) => {
      blocks = block_text(content);
      &blocks
    }
  };
  (!text.is_empty()).then(|| format!("[{label}]: {text}"))
}

/// Serialize conversation messages to text so the model summarizes rather
/// than continues. Tool results are truncated.
///
/// Tool calls are serialized with a sequential `#N` prefix and results
/// repeat the matching index, so repeated calls of the same tool pair
/// unambiguously (TS #2424).
#[must_use]
pub fn serialize_conversation(messages: &[AgentMessage]) -> String {
  let mut parts: Vec<String> = Vec::new();
  let mut tool_call_indices: std::collections::HashMap<&str, usize> =
    std::collections::HashMap::new();
  let mut tool_call_index: usize = 0;
  for message in messages {
    match message {
      AgentMessage::User(user) => parts.extend(message_line("User", &user.content)),
      AgentMessage::Assistant(assistant) => {
        let mut text_parts: Vec<&str> = Vec::new();
        let mut tool_calls: Vec<String> = Vec::new();
        for block in &assistant.content {
          match block {
            eukhe_types::ai::AssistantContentBlock::Text(text) => {
              text_parts.push(&text.text);
            }
            eukhe_types::ai::AssistantContentBlock::Thinking(_) => {}
            eukhe_types::ai::AssistantContentBlock::ToolCall(call) => {
              let args = call
                .arguments
                .iter()
                .map(|(key, value)| {
                  format!("{key}={}", serde_json::to_value(value).unwrap_or_default())
                })
                .collect::<Vec<_>>()
                .join(", ");
              tool_call_index += 1;
              tool_call_indices.insert(&call.id, tool_call_index);
              tool_calls.push(format!("#{tool_call_index} {}({args})", call.name));
            }
          }
        }
        if !text_parts.is_empty() {
          parts.push(format!("[Assistant]: {}", text_parts.join("\n")));
        }
        if !tool_calls.is_empty() {
          parts.push(format!("[Assistant tool calls]: {}", tool_calls.join("; ")));
        }
      }
      AgentMessage::ToolResult(result) => {
        let content = block_text(&result.content);
        if !content.is_empty() {
          let index_suffix = tool_call_indices
            .get(result.tool_call_id.as_str())
            .map_or_default(|index| format!(" #{index}"));
          let label = if result.is_error {
            format!("[Tool result ({}, error){index_suffix}]", result.tool_name)
          } else {
            format!("[Tool result ({}){index_suffix}]", result.tool_name)
          };
          parts.push(format!(
            "{label}: {}",
            truncate_for_summary(&content, TOOL_RESULT_MAX_CHARS)
          ));
        }
      }
      AgentMessage::Custom(custom) => parts.extend(message_line("Custom", &custom.content)),
      AgentMessage::BashExecution(bash) => {
        parts.push(format!("[Bash execution]: {}", bash.command));
      }
      AgentMessage::BranchSummary(summary) => {
        parts.push(format!("[Branch summary]: {}", summary.summary));
      }
      AgentMessage::CompactionSummary(summary) => {
        parts.push(format!("[Compaction summary]: {}", summary.summary));
      }
    }
  }
  parts.join("\n\n")
}

/// The summarizer's system prompt.
pub const SUMMARIZATION_SYSTEM_PROMPT: &str = "You are a context summarization assistant. Your task is to read a conversation between a user and an AI coding assistant, then produce a structured summary following the exact format specified.\n\nDo NOT continue the conversation. Do NOT respond to any questions in the conversation. ONLY output the structured summary.";

#[cfg(test)]
#[path = "utils_tests.rs"]
mod tests;

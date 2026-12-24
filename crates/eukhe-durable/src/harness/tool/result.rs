use eukhe_ai::utils::text::MessageContent;
use std::fmt::Write as _;

use eukhe_bend::rules::bound;
use eukhe_chord::json::from_json;
use eukhe_types::output::describe_bound;
use eukhe_types::pi_ai::{
  JsonValue as PiJsonValue, Message, TextContent, ToolCall, ToolResultMessage, UserContentBlock,
};
use eukhe_types::slash_commands::edit_distance;

use crate::entries::{ToolResultData, TOOL_RESULT_ENTRY};
use crate::harness::live::SlotProgress;
use crate::harness::output::{bound_output, OutputLimits};
use crate::harness::types::{
  OmittedAt, OmittedOutput, OutputRetain, ToolDiagnostic, ToolDiagnosticSeverity,
  ToolExecutionResult,
};
use crate::harness::usage::{record_usage, UsageBucket};
use crate::session::{SessionResult, Tx};
use crate::types::{ConversationId, TypedEntry, TypedEntryDraft};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ToolEnding {
  Completed,
  Aborted,
  Failed { message: String },
}

pub(super) fn tool_diagnostic(code: &str, message: &str) -> ToolDiagnostic {
  ToolDiagnostic {
    omitted: None,
    artifact: None,
    lines: None,
    severity: ToolDiagnosticSeverity::Error,
    code: Some(code.to_owned()),
    message: message.to_owned(),
  }
}

#[must_use]
pub fn harness_error(code: &str, message: &str) -> ToolExecutionResult {
  ToolExecutionResult {
    output: Some(Vec::new()),
    is_error: Some(true),
    diagnostics: Some(vec![tool_diagnostic(code, message)]),
    ..ToolExecutionResult::default()
  }
}

const MIN_SUGGESTION_SEGMENT: usize = 3;

const MAX_SUGGESTIONS: usize = 3;

#[must_use]
pub(crate) fn tool_unavailable_message<'a>(
  name: &str,
  offered: impl IntoIterator<Item = &'a str>,
) -> String {
  let mut candidates: Vec<&str> = offered
    .into_iter()
    .filter(|candidate| *candidate != name)
    .collect();
  candidates.sort_unstable();
  candidates.dedup();
  let length = name.chars().count();
  let threshold = if length <= 3 { 1 } else { (length / 3).max(2) };
  let lower = name.to_lowercase();
  let mut near: Vec<(usize, &str)> = candidates
    .iter()
    .map(|&candidate| (edit_distance(&lower, &candidate.to_lowercase()), candidate))
    .filter(|(distance, _)| *distance <= threshold)
    .collect();
  near.sort_unstable();
  let mut suggestions: Vec<&str> = near.into_iter().map(|(_, candidate)| candidate).collect();
  let mut segments: Vec<&str> = ["__", "_"]
    .iter()
    .filter_map(|boundary| name.rfind(boundary).map(|at| &name[at + boundary.len()..]))
    .filter(|segment| segment.chars().count() >= MIN_SUGGESTION_SEGMENT)
    .collect();
  segments.dedup();
  segments.sort_by_key(|segment| std::cmp::Reverse(segment.len()));
  for segment in &segments {
    for &candidate in &candidates {
      let ends_with_segment = candidate
        .strip_suffix(segment)
        .is_some_and(|head| head.is_empty() || head.ends_with('_'));
      if ends_with_segment && !suggestions.contains(&candidate) {
        suggestions.push(candidate);
      }
    }
  }
  suggestions.truncate(MAX_SUGGESTIONS);
  match suggestions.as_slice() {
    [] => format!("Tool {name} is not available"),
    [only] => format!("Tool {name} is not available. Did you mean {only}?"),
    closest => format!(
      "Tool {name} is not available. Closest available: {}",
      closest.join(", ")
    ),
  }
}

pub(super) fn truncated(
  dropped_lines: u64,
  dropped_bytes: u64,
  retain: OutputRetain,
  still: bool,
) -> Option<ToolDiagnostic> {
  let at = match bound::notice(retain == OutputRetain::Tail, dropped_bytes, still)? {
    bound::At::End => OmittedAt::End,
    bound::At::Start => OmittedAt::Start,
  };
  Some(ToolDiagnostic {
    severity: ToolDiagnosticSeverity::Warn,
    code: Some("truncated".to_owned()),
    message: "Output truncated.".to_owned(),
    omitted: Some(OmittedOutput {
      bytes: dropped_bytes,
      lines: dropped_lines,
      at,
    }),
    artifact: None,
    lines: None,
  })
}

pub(super) fn text_output(text: &str) -> Vec<UserContentBlock> {
  if text.is_empty() {
    Vec::new()
  } else {
    vec![UserContentBlock::Text(TextContent::new(text))]
  }
}

pub(super) fn from_slot(
  slot: Option<&SlotProgress>,
  retain: OutputRetain,
  code: &str,
  message: &str,
) -> ToolExecutionResult {
  let empty = SlotProgress::default();
  let slot = slot.unwrap_or(&empty);
  let mut diagnostics = slot.diagnostics.clone().unwrap_or_default();
  diagnostics.extend(truncated(
    slot.dropped_lines.unwrap_or(0),
    slot.dropped_bytes.unwrap_or(0),
    retain,
    true,
  ));
  diagnostics.push(tool_diagnostic(code, message));
  let output = text_output(slot.output.as_deref().unwrap_or_default());
  ToolExecutionResult {
    output: Some(output),
    is_error: Some(true),
    details: slot.details.clone(),
    usage: slot.usage,
    diagnostics: Some(diagnostics),
    ..ToolExecutionResult::default()
  }
}

fn severity_text(severity: ToolDiagnosticSeverity) -> &'static str {
  match severity {
    ToolDiagnosticSeverity::Info => "info",
    ToolDiagnosticSeverity::Warn => "warn",
    ToolDiagnosticSeverity::Error => "error",
  }
}

fn render_diagnostics(diagnostics: &[ToolDiagnostic]) -> String {
  let lines: Vec<String> = diagnostics
    .iter()
    .map(|diagnostic| {
      let mut line = format!(
        "[{}] {}",
        severity_text(diagnostic.severity),
        diagnostic.message
      );
      let bound = describe_bound(diagnostic.omitted.as_ref(), diagnostic.artifact.as_deref());
      if !bound.is_empty() {
        let _infallible = write!(line, " {bound}");
      }
      if let Some(lines) = &diagnostic.lines {
        let _infallible = write!(line, " Lines {}-{}.", lines.first, lines.last);
      }
      line
    })
    .collect();
  format!("<harness>\n{}\n</harness>", lines.join("\n"))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolResultMeta {
  pub timestamp: f64,
  pub duration_ms: Option<u64>,
}

/// # Errors
pub async fn append_tool_result(
  tx: &Tx,
  conversation_id: ConversationId,
  call: &ToolCall,
  result: &ToolExecutionResult,
  meta: ToolResultMeta,
) -> SessionResult<TypedEntry<ToolResultData>> {
  let ToolResultMeta {
    timestamp,
    duration_ms,
  } = meta;
  let diagnostics = result.diagnostics.clone().unwrap_or_default();
  let mut content = result.output.clone().unwrap_or_default();
  if !diagnostics.is_empty() {
    content.push(UserContentBlock::Text(TextContent::new(
      render_diagnostics(&diagnostics),
    )));
  }
  let details = result
    .details
    .as_ref()
    .map(from_json::<PiJsonValue>)
    .transpose()?;
  let message = ToolResultMessage {
    tool_call_id: call.id.clone(),
    tool_name: call.name.clone(),
    content,
    details,
    usage: result.usage,
    nested_calls: None,
    is_error: result.is_error.unwrap_or(false),
    timestamp: timestamp_ms(timestamp),
    duration_ms,
  };
  if let Some(usage) = &result.usage {
    record_usage(tx, conversation_id, UsageBucket::Tools, &call.name, usage).await?;
  }
  tx.append_typed_entry(
    &TOOL_RESULT_ENTRY,
    conversation_id,
    TypedEntryDraft {
      model: Some(vec![Message::ToolResult(message)]),
      data: ToolResultData { diagnostics },
      head: None,
      edits: None,
    },
  )
  .await
}

#[expect(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "the Harness clock is a non-negative millisecond time"
)]
fn timestamp_ms(timestamp: f64) -> u64 {
  timestamp as u64
}

pub(super) struct BoundedContent {
  pub(super) content: Vec<UserContentBlock>,
  pub(super) dropped_bytes: usize,
  pub(super) dropped_lines: usize,
}

pub(super) fn bound_content(
  content: Vec<UserContentBlock>,
  limits: &OutputLimits,
) -> BoundedContent {
  let joined = content.content_text("");
  let bounded = bound_output(&joined, limits);
  if bounded.dropped_bytes == 0 {
    return BoundedContent {
      content,
      dropped_bytes: 0,
      dropped_lines: 0,
    };
  }
  let mut texts = content
    .iter()
    .enumerate()
    .filter_map(|(index, item)| matches!(item, UserContentBlock::Text(_)).then_some(index));
  let keep = match limits.retain {
    OutputRetain::Head => texts.next(),
    OutputRetain::Tail => texts.next_back(),
  };
  let mut result = Vec::new();
  let mut text = Some(bounded.text);
  for (index, item) in content.into_iter().enumerate() {
    match item {
      UserContentBlock::Image(_) => result.push(item),
      UserContentBlock::Text(mut item) => {
        if Some(index) == keep {
          item.text = text.take().unwrap_or_default().into();
          result.push(UserContentBlock::Text(item));
        }
      }
    }
  }
  BoundedContent {
    content: result,
    dropped_bytes: bounded.dropped_bytes,
    dropped_lines: bounded.dropped_lines,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unavailable_tool_names_the_closest_offered_tools() {
    let message =
      |name: &str, offered: &[&str]| tool_unavailable_message(name, offered.iter().copied());
    assert_eq!(
      message("ghost", &["echo", "read"]),
      "Tool ghost is not available"
    );
    assert_eq!(
      message("Raed", &["grep", "read", "edit", "read"]),
      "Tool Raed is not available. Did you mean read?"
    );
    assert_eq!(
            message("server__read", &["mcp__server_x9__read", "grep", "mcp__other__read"]),
            "Tool server__read is not available. Closest available: mcp__other__read, mcp__server_x9__read"
        );
    assert_eq!(
      message(
        "x_find",
        &["d_find", "find_x", "c_find", "a_find", "b_find", "fnd"]
      ),
      "Tool x_find is not available. Closest available: a_find, b_find, c_find"
    );
    assert_eq!(
      message("lsp_ref", &["lsp_refs", "ast_ref"]),
      "Tool lsp_ref is not available. Closest available: lsp_refs, ast_ref"
    );
  }
}

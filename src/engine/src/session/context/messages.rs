use crate::orchestration::agent_messaging::sanitize_message_header_value;
use crate::orchestration::cron::AgentCronJob;
use eukhe_types::ai::{TextContent, UserContent, UserContentBlock, UserMessage};
use eukhe_types::effects::command_excerpt;
use eukhe_types::input_origin::Report;
use eukhe_types::job::JobSettled;
use eukhe_types::output::{bound_notice, OmittedOutput};
use eukhe_types::session::AgentMessage;
use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::Arc;

pub const COMPACTION_SUMMARY_PREFIX: &str = "[compaction-summary]\n\nThe conversation history before this point was compacted into the following summary.\nThe retained messages below are authoritative; this summary may lag behind them.\n\n<summary>\n";
pub const COMPACTION_SUMMARY_SUFFIX: &str = "\n</summary>";
pub const BRANCH_SUMMARY_PREFIX: &str = "[branch-summary]\n\nThe following is a summary of a branch that this conversation came back from:\n\n<summary>\n";
pub const BRANCH_SUMMARY_SUFFIX: &str = "\n</summary>";

pub use eukhe_types::slash_commands::{
  SESSION_SLASH_COMMAND_CUSTOM_TYPE, SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
};
pub const COMPACTION_OUTCOME_CUSTOM_TYPE: &str = "compaction_outcome";
pub const REFINEMENT_OUTCOME_CUSTOM_TYPE: &str = "refinement_outcome";
pub const REFINEMENT_NOTICE_CUSTOM_TYPE: &str = "refinement_notice";
pub const REFINEMENT_AUDIT_CUSTOM_TYPE: &str = "eukhe.refinement";
pub const HARNESS_DIGEST_CUSTOM_TYPE: &str = "harness_digest";
pub const PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE: &str = "provider_retry_outcome";
pub const HEARTBEAT_PROMPT_CUSTOM_TYPE: &str = "heartbeat_prompt";
pub const ASYNC_BASH_COMPLETION_CUSTOM_TYPE: &str = "async_bash_completion";
pub const JOB_SETTLED_CUSTOM_TYPE: &str = "job_settled";
pub const SESSION_RENAMED_CUSTOM_TYPE: &str = "session_renamed";
pub const ASYNC_BASH_COMPLETION_PREVIEW_LABEL: &str = "Background command finished";
pub const HEARTBEAT_PROMPT_PREVIEW_LABEL: &str = "Heartbeat prompt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionOutcomeReason {
  Threshold,
  Overflow,
  Requested,
}

impl CompactionOutcomeReason {
  #[must_use]
  pub fn wire(self) -> &'static str {
    match self {
      Self::Threshold => "threshold",
      Self::Overflow => "overflow",
      Self::Requested => "requested",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionOutcomeKind {
  Skipped,
  Cancelled,
  Failed,
}

impl CompactionOutcomeKind {
  #[must_use]
  pub fn wire(self) -> &'static str {
    match self {
      Self::Skipped => "skipped",
      Self::Cancelled => "cancelled",
      Self::Failed => "failed",
    }
  }
}

fn now_millis() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |duration| duration.as_millis() as u64)
}

#[must_use]
pub fn provider_retry_recovered_text(attempts: u32, last_error: &str) -> String {
  format!("Recovered after {attempts} retries: {last_error}")
}

#[must_use]
pub fn provider_retry_exhausted_text(attempts: u32, final_error: &str) -> String {
  if attempts == 0 {
    format!("! Error: {final_error}")
  } else {
    format!("! Error: Retry failed after {attempts} attempts: {final_error}")
  }
}

#[must_use]
pub fn provider_retry_outcome_text(success: bool, attempts: u32, error: &str) -> String {
  if success {
    provider_retry_recovered_text(attempts, error)
  } else {
    provider_retry_exhausted_text(attempts, error)
  }
}

#[must_use]
pub fn create_provider_retry_outcome_message(
  success: bool,
  attempts: u32,
  error: &str,
) -> eukhe_types::session::CustomMessage {
  let content = provider_retry_outcome_text(success, attempts, error);
  eukhe_types::session::CustomMessage {
    custom_type: PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE.to_string(),
    content: UserContent::Text(content),
    display: true,
    details: Some(serde_json::json!({
        "success": success,
        "attempts": attempts,
        "finalError": error,
    })),
    timestamp: now_millis(),
    rest: serde_json::Map::default(),
  }
}

#[must_use]
pub fn create_compaction_outcome_message(
  content: &str,
  reason: CompactionOutcomeReason,
  outcome: CompactionOutcomeKind,
) -> eukhe_types::session::CustomMessage {
  eukhe_types::session::CustomMessage {
    custom_type: COMPACTION_OUTCOME_CUSTOM_TYPE.to_string(),
    content: UserContent::Text(content.to_string()),
    display: true,
    details: Some(serde_json::json!({
        "reason": reason.wire(),
        "outcome": outcome.wire(),
    })),
    timestamp: now_millis(),
    rest: serde_json::Map::default(),
  }
}

#[must_use]
pub fn heartbeat_report(job: &AgentCronJob) -> Report {
  Report::Heartbeat {
    schedule: sanitize_message_header_value(&job.schedule.expression),
    run: job.run_count,
  }
}

#[must_use]
pub fn create_heartbeat_prompt_message(
  job: &AgentCronJob,
  timestamp: u64,
) -> eukhe_types::session::CustomMessage {
  let content = heartbeat_report(job).render(&job.prompt);
  let mut details = serde_json::Map::new();
  details.insert("jobId".to_string(), serde_json::json!(job.id));
  details.insert(
    "schedule".to_string(),
    serde_json::json!(job.schedule.expression),
  );
  details.insert(
    "status".to_string(),
    serde_json::to_value(job.status).unwrap_or(serde_json::Value::Null),
  );
  details.insert("runCount".to_string(), serde_json::json!(job.run_count));
  if let Some(next_run_at) = &job.next_run_at {
    details.insert("nextRunAt".to_string(), serde_json::json!(next_run_at));
  }
  if let Some(last_run_at) = &job.last_run_at {
    details.insert("lastRunAt".to_string(), serde_json::json!(last_run_at));
  }
  eukhe_types::session::CustomMessage {
    custom_type: HEARTBEAT_PROMPT_CUSTOM_TYPE.to_string(),
    content: UserContent::Text(content),
    display: true,
    details: Some(serde_json::Value::Object(details)),
    timestamp,
    rest: serde_json::Map::default(),
  }
}

const JOB_OUTPUT_PREVIEW_LINES: usize = 12;
const JOB_OUTPUT_PREVIEW_BYTES: usize = 1200;

fn preview_line(line: &str) -> Cow<'_, str> {
  if line.starts_with("$ ") {
    command_excerpt(line)
  } else {
    Cow::Borrowed(line)
  }
}

fn preview_byte_edge(chars: impl Iterator<Item = char>, budget: usize) -> String {
  let mut edge = String::new();
  for ch in chars {
    if edge.len() + ch.len_utf8() > budget {
      break;
    }
    edge.push(ch);
  }
  edge
}

fn preview_job_output(output: &str, lines: usize) -> String {
  const HEAD: usize = 2;
  const TAIL: usize = 8;
  let bytes = output.len();
  if lines == 1 {
    if output.starts_with("$ ") {
      return command_excerpt(output).into_owned();
    }
    let head = &output[..output.floor_char_boundary(JOB_OUTPUT_PREVIEW_BYTES / 2)];
    let tail = &output[output.ceil_char_boundary(bytes - JOB_OUTPUT_PREVIEW_BYTES / 2)..];
    let omitted = bytes - head.len() - tail.len();
    return format!("{head}\n... ({omitted} bytes omitted, {bytes} bytes total)\n{tail}");
  }

  let mut remaining = output.lines();
  let mut selected = Vec::with_capacity(HEAD + TAIL + 1);
  selected.extend(remaining.by_ref().take(HEAD).map(preview_line));
  selected.extend(remaining.rev().take(TAIL).map(preview_line));
  selected[HEAD..].reverse();
  let earlier = lines - selected.len();
  let size = selected.iter().map(|line| line.len()).sum::<usize>() + selected.len() - 1;
  if earlier == 0 && size <= JOB_OUTPUT_PREVIEW_BYTES {
    return selected.join("\n");
  }
  let marker = if earlier > 0 {
    format!("... (+{earlier} earlier lines, {bytes} bytes total)")
  } else {
    format!("... ({bytes} bytes total)")
  };
  if size + marker.len() < JOB_OUTPUT_PREVIEW_BYTES {
    selected.insert(HEAD, Cow::Owned(marker));
    return selected.join("\n");
  }

  let budget = (JOB_OUTPUT_PREVIEW_BYTES - marker.len() - 2) / 2;
  let mut chars = selected
    .iter()
    .flat_map(|line| line.chars().chain(std::iter::once('\n')));
  chars.next_back();
  let mut preview = preview_byte_edge(chars.clone(), budget);
  preview.push('\n');
  preview.push_str(&marker);
  preview.push('\n');
  preview.extend(preview_byte_edge(chars.rev(), budget).chars().rev());
  preview
}

#[must_use]
pub fn create_job_settled_message(
  settled: &JobSettled,
  timestamp: u64,
) -> eukhe_types::session::CustomMessage {
  let report = settled.report();
  let (custom_type, content, details) = match settled {
    JobSettled::Bash {
      pid,
      command,
      exit_code,
      stopped_by,
    } => {
      let mut details = serde_json::json!({
          "pid": pid,
          "command": command,
          "exitCode": exit_code,
      });
      if let Some(stopper) = stopped_by {
        details["stoppedBy"] = serde_json::Value::from(stopper.label());
      }
      let excerpt = serde_json::to_string(&command_excerpt(command)).unwrap_or_default();
      (
        ASYNC_BASH_COMPLETION_CUSTOM_TYPE,
        report.render(&format!("Command: {excerpt}")),
        details,
      )
    }
    JobSettled::Cell {
      job,
      status,
      output,
    }
    | JobSettled::Shell {
      job,
      status,
      output,
    } => {
      let lines = output.lines().count();
      let bytes = output.len();
      let truncated = lines > JOB_OUTPUT_PREVIEW_LINES || bytes > JOB_OUTPUT_PREVIEW_BYTES;

      let preview = if truncated {
        Cow::Owned(preview_job_output(output, lines))
      } else {
        Cow::Borrowed(output.as_str())
      };
      (
        JOB_SETTLED_CUSTOM_TYPE,
        report.render(&preview),
        serde_json::json!({
            "job": job.as_str(),
            "status": status.label(),
            "outputBytes": bytes,
            "outputLines": lines,
            "outputTruncated": truncated,
        }),
      )
    }
  };
  eukhe_types::session::CustomMessage {
    custom_type: custom_type.to_string(),
    content: UserContent::Text(content),
    display: true,
    details: Some(details),
    timestamp,
    rest: serde_json::Map::default(),
  }
}

fn bash_output_to_text(
  output: &str,
  exit_code: Option<i64>,
  cancelled: bool,
  omitted: Option<&OmittedOutput>,
  artifact: Option<&str>,
) -> String {
  let mut text = String::new();
  if output.is_empty() {
    text.push_str("(no output)");
  } else {
    let mut rest = output;
    let mut fence_len = 3;
    while let Some((_, after_tick)) = rest.split_once('`') {
      rest = after_tick.trim_start_matches('`');
      fence_len = fence_len.max(after_tick.len() - rest.len() + 2);
    }
    text.reserve(output.len() + 2 * fence_len + 2);
    text.extend(std::iter::repeat_n('`', fence_len));
    text.push('\n');
    text.push_str(output);
    text.push('\n');
    text.extend_from_within(..fence_len);
  }
  if cancelled {
    text.push_str("\n\n(command cancelled)");
  } else if let Some(code) = exit_code.filter(|&code| code != 0) {
    let _ = write!(text, "\n\nCommand exited with code {code}");
  }
  if omitted.is_some() || artifact.is_some() {
    text.push_str("\n\n");
    text.push_str(&bound_notice(omitted, artifact));
  }
  text
}

#[must_use]
pub fn bash_execution_to_text(message: &eukhe_types::session::BashExecutionMessage) -> String {
  format!(
    "Ran `{}`\n{}",
    message.command,
    bash_output_to_text(
      &message.output,
      message.exit_code,
      message.cancelled,
      message.omitted.as_ref(),
      message.artifact.as_deref(),
    )
  )
}

fn text_block(text: impl Into<Arc<str>>) -> UserContentBlock {
  UserContentBlock::Text(TextContent {
    text: text.into(),
    text_signature: None,
    rest: serde_json::Map::default(),
    cache_breakpoint: None,
  })
}

#[must_use]
pub fn convert_to_llm(messages: &[AgentMessage]) -> Vec<AgentMessage> {
  let mut out = Vec::new();
  for message in messages {
    let converted = match message {
      AgentMessage::BashExecution(bash) => {
        if bash.exclude_from_context.unwrap_or(false) {
          continue;
        }
        AgentMessage::User(UserMessage {
          content: UserContent::Blocks(vec![text_block(bash_execution_to_text(bash))]),
          timestamp: bash.timestamp,
          rest: serde_json::Map::default(),
        })
      }
      AgentMessage::Custom(custom) => {
        if matches!(
          custom.custom_type.as_str(),
          SESSION_SLASH_COMMAND_CUSTOM_TYPE
            | SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE
            | COMPACTION_OUTCOME_CUSTOM_TYPE
            | REFINEMENT_OUTCOME_CUSTOM_TYPE
            | PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE
            | HARNESS_DIGEST_CUSTOM_TYPE
            | crate::session::prompts::model_prompts::MODEL_PROMPT_ERROR_CUSTOM_TYPE
            | crate::session::settings::SETTINGS_ERROR_CUSTOM_TYPE
            | crate::session::context::compaction::auxiliary_model::AUXILIARY_MODEL_NOTICE_CUSTOM_TYPE
            | crate::session::models::DEFAULT_MODEL_NOTICE_CUSTOM_TYPE
            | crate::session::models::MODEL_BACKUP_SWITCH_CUSTOM_TYPE
            | crate::execution::rlm::kernel_unavailable_notice::KERNEL_UNAVAILABLE_CUSTOM_TYPE
            | eukhe_types::custom_type::WORKER_RESTART_NOTICE_CUSTOM_TYPE
            | eukhe_types::custom_type::OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE
            | eukhe_types::custom_type::SPAWN_FAILED_NOTICE_CUSTOM_TYPE
        ) {
          continue;
        }
        let content = match custom.content.clone() {
          UserContent::Text(text) => UserContent::Blocks(vec![text_block(text)]),
          blocks @ UserContent::Blocks(_) => blocks,
        };
        AgentMessage::User(UserMessage {
          content,
          timestamp: custom.timestamp,
          rest: serde_json::Map::default(),
        })
      }
      AgentMessage::BranchSummary(summary) => AgentMessage::User(UserMessage {
        content: UserContent::Blocks(vec![text_block(format!(
          "{BRANCH_SUMMARY_PREFIX}{}{BRANCH_SUMMARY_SUFFIX}",
          summary.summary
        ))]),
        timestamp: summary.timestamp,
        rest: serde_json::Map::default(),
      }),
      AgentMessage::CompactionSummary(summary) => AgentMessage::User(UserMessage {
        content: UserContent::Blocks(vec![text_block(format!(
          "{COMPACTION_SUMMARY_PREFIX}{}{COMPACTION_SUMMARY_SUFFIX}",
          summary.summary
        ))]),
        timestamp: summary.timestamp,
        rest: serde_json::Map::default(),
      }),
      AgentMessage::User(_) | AgentMessage::Assistant(_) | AgentMessage::ToolResult(_) => {
        message.clone()
      }
    };
    out.push(converted);
  }
  out
}

#[test]
fn multiline_previews_bound_the_marker_and_keep_disjoint_edges() {
  for lines in 2..=13 {
    let output = format!("first\n{}{}last", "x\n".repeat(lines - 2), "𐐀".repeat(400));
    let preview = preview_job_output(&output, lines);
    assert!(preview.len() <= JOB_OUTPUT_PREVIEW_BYTES);
    assert!(preview.starts_with("first\n"));
    assert!(preview.ends_with("last"));
    assert_eq!(preview.matches("first").count(), 1);
    assert_eq!(preview.matches("bytes total").count(), 1);
  }
  let command = format!("first\n$ {}\nlast", "x".repeat(1500));
  let preview = preview_job_output(&command, command.lines().count());
  assert_eq!(preview.lines().count(), 3);
  assert!(preview.starts_with("first\n$ "));
  assert!(preview.ends_with("\nlast"));
}

#[cfg(test)]
#[path = "messages_tests.rs"]
mod tests;

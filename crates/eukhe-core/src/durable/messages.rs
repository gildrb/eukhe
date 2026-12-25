use crate::agent_messaging::sanitize_message_header_value;
use crate::cron::AgentCronJob;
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
/// Audit entry type recording each applied refinement.
pub const REFINEMENT_AUDIT_CUSTOM_TYPE: &str = "eukhe.refinement";
/// The custom type of the harness-digest rows older sessions carry; they
/// never reach the model.
pub const HARNESS_DIGEST_CUSTOM_TYPE: &str = "harness_digest";
/// The durable single-row disclosure of one provider-retry episode
/// (SANCTIONED DIVERGENCE from TS, operator ruling 2026-09-23: the TS chat
/// leaves one error row per failed attempt, which a 429-storm turned into
/// chat spam): a `provider_retry_outcome` custom message carrying the one
/// resolved/terminal row of the whole episode, with
/// `{success, attempts, finalError}` details. Like the compaction outcome
/// it is a user-facing disclosure, never model context — `convert_to_llm`
/// drops it.
pub const PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE: &str = "provider_retry_outcome";
pub const HEARTBEAT_PROMPT_CUSTOM_TYPE: &str = "heartbeat_prompt";
/// TS `ASYNC_BASH_COMPLETION_CUSTOM_TYPE`: the durable row a detached
/// kernel bash completion admits as the woken turn's injected prompt.
pub const ASYNC_BASH_COMPLETION_CUSTOM_TYPE: &str = "async_bash_completion";
/// The durable row a settled detached `python` cell admits as the woken
/// turn's injected prompt.
pub const JOB_SETTLED_CUSTOM_TYPE: &str = "job_settled";
/// TS `SESSION_RENAMED_CUSTOM_TYPE` (#2529): the displayed notice a
/// rename that changed an existing name leaves in the renamed session's
/// transcript.
pub const SESSION_RENAMED_CUSTOM_TYPE: &str = "session_renamed";
/// TS `ASYNC_BASH_COMPLETION_PREVIEW_LABEL`: the queue-strip label the
/// notice's queued row carries (the TUI renders it with its own label,
/// no lane prefix).
pub const ASYNC_BASH_COMPLETION_PREVIEW_LABEL: &str = "Background command finished";
/// The queue-strip preview label for a parked heartbeat fire (TS
/// `HEARTBEAT_PROMPT_PREVIEW_LABEL`): the queued row reads
/// `Heartbeat prompt: <content>` instead of the lane-labeled preview.
pub const HEARTBEAT_PROMPT_PREVIEW_LABEL: &str = "Heartbeat prompt";

/// Why an unsuccessful compaction ran (TS `CompactionOutcomeReason`): the
/// automatic threshold trigger, the overflow recovery, or the model's
/// `compact.run` request consumed at a turn boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionOutcomeReason {
  /// The context crossed the auto-compaction threshold.
  Threshold,
  /// A context-overflow recovery attempt.
  Overflow,
  /// The model requested the compaction (`compact.run`).
  Requested,
}

impl CompactionOutcomeReason {
  /// The wire `reason` string: the outcome row's `details.reason` and the
  /// `compaction_end` event's `reason`.
  #[must_use]
  pub fn wire(self) -> &'static str {
    match self {
      Self::Threshold => "threshold",
      Self::Overflow => "overflow",
      Self::Requested => "requested",
    }
  }
}

/// How an unsuccessful compaction ended (TS `CompactionOutcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionOutcomeKind {
  /// Nothing to summarize (TS `CompactionSkippedError`).
  Skipped,
  /// Aborted mid-run.
  Cancelled,
  /// The summarization failed.
  Failed,
}

impl CompactionOutcomeKind {
  /// The wire `outcome` string: the outcome row's `details.outcome`.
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

/// The resolved-line text of a retry episode that recovered: the last
/// error plus how many retries it took. This is the ONE line the episode
/// leaves in the chat (live and rebuilt), replacing the per-attempt error
/// rows TS keeps.
#[must_use]
pub fn provider_retry_recovered_text(attempts: u32, last_error: &str) -> String {
  format!("Recovered after {attempts} retries: {last_error}")
}

/// The terminal-line text of a retry episode that gave up: the same text
/// the TS `auto_retry_end` live row carries, so the durable row and the
/// live one read identically. A zero-attempt failure (the
/// failure-scoped disclosure of a permanent classification on the first
/// attempt) never retried, so it reads as the plain provider failure it
/// is -- TS never emits this shape (that omission is the silent empty
/// message the disclosure now covers).
#[must_use]
pub fn provider_retry_exhausted_text(attempts: u32, final_error: &str) -> String {
  if attempts == 0 {
    format!("! Error: {final_error}")
  } else {
    format!("! Error: Retry failed after {attempts} attempts: {final_error}")
  }
}

/// The retry episode row text: recovered line on success, exhausted line
/// otherwise.
#[must_use]
pub fn provider_retry_outcome_text(success: bool, attempts: u32, error: &str) -> String {
  if success {
    provider_retry_recovered_text(attempts, error)
  } else {
    provider_retry_exhausted_text(attempts, error)
  }
}

/// The durable disclosure row of one provider-retry episode (see
/// [`PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE`]): `content` carries the row text
/// the chat renders, `details` the structured verdict.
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

/// The durable disclosure row for an unsuccessful compaction (TS
/// `createCompactionOutcomeMessage`): a `compaction_outcome` custom message
/// carrying the outcome message and `{reason, outcome}` details. It is a
/// user-facing disclosure, never model context — `convert_to_llm` drops it,
/// so the KV-cacheable prefix is unaffected.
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

/// The report of one heartbeat fire: the sanitized schedule and the run.
#[must_use]
pub fn heartbeat_report(job: &AgentCronJob) -> Report {
  Report::Heartbeat {
    schedule: sanitize_message_header_value(&job.schedule.expression),
    run: job.run_count,
  }
}

/// The durable heartbeat delivery row (TS `createHeartbeatPromptMessage`):
/// a `heartbeat_prompt` custom message carrying the job's prompt under the
/// `[heartbeat: <schedule> run#<n>]` header, with the job's run bookkeeping
/// in details. The header value is sanitized like every other
/// `[<kind> ...]` header (TS `sanitizeMessageHeaderValue`); the daemon's
/// fire delivers the row as the turn's injected prompt, so the transcript
/// renders the heartbeat component instead of a plain user message.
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

/// The job-settled notice's output preview bounds: a settled job's
/// transcript renders its first lines (the script's head) and its last
/// lines (where the outcome lives), never the whole wall.
const JOB_OUTPUT_PREVIEW_LINES: usize = 12;
const JOB_OUTPUT_PREVIEW_BYTES: usize = 1200;

/// Cap command echoes as in the effects report; keep outcome lines intact.
fn preview_line(line: &str) -> Cow<'_, str> {
  if line.starts_with("$ ") {
    command_excerpt(line)
  } else {
    Cow::Borrowed(line)
  }
}

/// Called only when the line or byte budget was exceeded.
#[must_use]
fn preview_job_output(output: &str, lines: usize) -> String {
  let bytes = output.len();
  // A lone oversized line has no useful head/tail line boundary. Keep
  // byte-bounded ends, rounding each cut inward to a UTF-8 boundary.
  if lines == 1 {
    if output.starts_with("$ ") {
      return command_excerpt(output).into_owned();
    }
    let head = &output[..output.floor_char_boundary(JOB_OUTPUT_PREVIEW_BYTES / 2)];
    let tail = &output[output.ceil_char_boundary(bytes - JOB_OUTPUT_PREVIEW_BYTES / 2)..];
    let omitted = bytes - head.len() - tail.len();
    return format!("{head}\n... ({omitted} bytes omitted, {bytes} bytes total)\n{tail}");
  }

  let mut preview = String::new();
  for line in output.lines().take(2) {
    preview.push_str(&preview_line(line));
    preview.push('\n');
  }
  let earlier = lines.saturating_sub(10);
  let _ = write!(
    preview,
    "... (+{earlier} earlier lines, {bytes} bytes total)"
  );
  let mut reversed = output.lines().rev();
  let tail: [_; 8] = std::array::from_fn(|_| reversed.next());
  for line in tail.into_iter().rev().flatten() {
    preview.push('\n');
    preview.push_str(&preview_line(line));
  }
  preview
}

/// The row a settled job admits as the woken turn's injected prompt (the
/// daemon's one job-settled wake; ADR 0010):
/// - a background kernel `bash()` command (TS
///   `createAsyncBashCompletionMessage`): an `async_bash_completion` row
///   carrying `[bash-done pid:N exit:M]` (`... stopped-by:S]` when a stop
///   ended it) plus the JSON-encoded command, with
///   `{pid, command, exitCode[, stoppedBy]}` in details; a later kernel
///   read that reaches the model first withdraws it through its details
///   (`bash.consumed`);
/// - a detached `python` cell or `bash` tool script: a `job_settled` row
///   carrying `[job-settled job:ID status:S]` plus its bounded output,
///   with `{job, status}` in details.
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
      // TS `JSON.stringify(details.command)`: the quoted, escaped command.
      let mut details = serde_json::json!({
          "pid": pid,
          "command": command,
          "exitCode": exit_code,
      });
      if let Some(stopper) = stopped_by {
        details["stoppedBy"] = serde_json::Value::from(stopper.label());
      }
      // The row is one line even for a script: the quoted excerpt.
      // The ledger (details.command) keeps the whole script.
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

/// Bash output rendered as a fenced block with a fence longer than any
/// backtick run inside the output.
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

/// Bash execution as user-facing text for LLM context.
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

/// The LLM message view of session messages: session-only roles become user
/// text turns; bookkeeping custom types drop out entirely.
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
            | crate::prompts::model_prompts::MODEL_PROMPT_ERROR_CUSTOM_TYPE
            | crate::durable::settings::SETTINGS_ERROR_CUSTOM_TYPE
            | crate::durable::compaction::auxiliary_model::AUXILIARY_MODEL_NOTICE_CUSTOM_TYPE
            | crate::durable::models::DEFAULT_MODEL_NOTICE_CUSTOM_TYPE
            | crate::durable::models::MODEL_BACKUP_SWITCH_CUSTOM_TYPE
            | crate::durable::rlm::kernel_unavailable_notice::KERNEL_UNAVAILABLE_CUSTOM_TYPE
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

#[cfg(test)]
#[path = "messages_tests.rs"]
mod tests;

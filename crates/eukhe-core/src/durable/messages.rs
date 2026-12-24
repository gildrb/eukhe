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

#[must_use]
fn preview_job_output(output: &str, lines: usize) -> String {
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
mod tests {
  use super::*;

  #[test]
  fn provider_retry_outcome_row_is_the_one_line_and_never_context() {
    let recovered =
      create_provider_retry_outcome_message(true, 3, "429 Too many concurrent requests");
    assert_eq!(recovered.custom_type, PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE);
    assert_eq!(
      recovered.content,
      UserContent::Text("Recovered after 3 retries: 429 Too many concurrent requests".to_string())
    );
    assert!(recovered.display);
    assert_eq!(
      recovered.details,
      Some(serde_json::json!({
          "success": true,
          "attempts": 3,
          "finalError": "429 Too many concurrent requests",
      }))
    );
    let exhausted = create_provider_retry_outcome_message(false, 2, "provider down");
    assert_eq!(
      exhausted.content,
      UserContent::Text("! Error: Retry failed after 2 attempts: provider down".to_string())
    );
    let converted = convert_to_llm(&[AgentMessage::Custom(recovered)]);
    assert!(
      converted.is_empty(),
      "outcome row must not convert to LLM context"
    );
  }

  #[test]
  fn model_prompt_error_row_is_never_context() {
    let message = crate::prompts::model_prompts::model_prompt_error_message(&[
      "/x/model-prompts.toml: bad TOML".to_string(),
    ]);
    assert_eq!(convert_to_llm(&[AgentMessage::Custom(message)]).len(), 0);
  }

  #[test]
  fn bash_output_fences_and_status() {
    let omitted = OmittedOutput {
      bytes: 9,
      lines: 2,
      at: eukhe_types::output::OmittedAt::AfterLine(1),
    };
    let rendered = bash_output_to_text(
      "has `ticks` inside",
      Some(1),
      false,
      Some(&omitted),
      Some("/tmp/full.txt"),
    );
    assert!(rendered.contains("```\nhas `ticks` inside\n```"));
    assert!(rendered.contains("Command exited with code 1"));
    assert!(rendered.ends_with("<harness>\n[info] Output bounded. 9 bytes (2 lines) omitted after line 1. Full output: /tmp/full.txt\n</harness>"));
    assert!(bash_output_to_text("", None, false, None, None).contains("(no output)"));
    let cancelled = bash_output_to_text("x", None, true, None, None);
    assert!(cancelled.contains("(command cancelled)"));
    let fenced = bash_output_to_text("a ``` b", None, false, None, None);
    assert!(fenced.contains("````\na ``` b\n````"));
  }

  #[test]
  fn conversion_wraps_summaries_and_drops_bookkeeping() {
    let messages = vec![
      AgentMessage::User(UserMessage {
        content: UserContent::Text("keep me".to_string()),
        timestamp: 0,
        rest: serde_json::Map::default(),
      }),
      AgentMessage::Custom(eukhe_types::session::CustomMessage {
        custom_type: SESSION_SLASH_COMMAND_CUSTOM_TYPE.to_string(),
        content: UserContent::Text("/model".to_string()),
        display: true,
        details: None,
        timestamp: 0,
        rest: serde_json::Map::default(),
      }),
      AgentMessage::Custom(eukhe_types::session::CustomMessage {
        custom_type: "arbitrary_note".to_string(),
        content: UserContent::Text("a note".to_string()),
        display: true,
        details: None,
        timestamp: 0,
        rest: serde_json::Map::default(),
      }),
      AgentMessage::BranchSummary(eukhe_types::session::BranchSummaryMessage {
        summary: "the branch".to_string(),
        from_id: "x".to_string(),
        timestamp: 0,
      }),
      AgentMessage::CompactionSummary(eukhe_types::session::CompactionSummaryMessage {
        summary: "the story".to_string(),
        tokens_before: 1,
        retained_message_count: None,
        custom_instructions: None,
        timestamp: 0,
      }),
    ];
    let converted = convert_to_llm(&messages);
    assert_eq!(converted.len(), 4);
    assert!(matches!(converted[0], AgentMessage::User(_)));
    let note = match &converted[1] {
      AgentMessage::User(user) => user.content.text(),
      _ => panic!("expected user"),
    };
    assert_eq!(note, "a note");
    let branch = match &converted[2] {
      AgentMessage::User(user) => user.content.text(),
      _ => panic!("expected user"),
    };
    assert!(branch.contains("[branch-summary]"));
    assert!(branch.contains("the branch"));
    let compaction = match &converted[3] {
      AgentMessage::User(user) => user.content.text(),
      _ => panic!("expected user"),
    };
    assert!(compaction.contains("[compaction-summary]"));
    assert!(compaction.contains("the story"));
  }

  #[test]
  fn heartbeat_prompt_message_matches_the_ts_shape() {
    let job = AgentCronJob {
      id: "job-1".to_string(),
      status: crate::cron::JobStatus::Active,
      source: crate::cron::JobSource::RlmHeartbeat,
      runtime_kind: None,
      delivery_mode: Some(crate::cron::DeliveryMode::Steer),
      active_session_id: "live-1".to_string(),
      session_id: "session-1".to_string(),
      session_file: "/w/session.jsonl".to_string(),
      cwd: "/w".to_string(),
      label: Some("mission".to_string()),
      prompt: "check the mission".to_string(),
      schedule: crate::cron::AgentCronSchedule {
        kind: crate::cron::ScheduleKind::Interval,
        expression: "every 10m".to_string(),
        interval_ms: Some(600_000),
      },
      created_at: "2026-09-22T00:00:00.000Z".to_string(),
      updated_at: "2026-09-22T00:00:00.000Z".to_string(),
      next_run_at: Some("2026-09-22T00:10:00.000Z".to_string()),
      last_run_at: None,
      last_skipped_at: None,
      last_error: None,
      run_count: 0,
      failure_streak: 0,
    };
    let message = create_heartbeat_prompt_message(&job, 1_000);
    assert_eq!(message.custom_type, "heartbeat_prompt");
    assert!(message.display);
    assert_eq!(message.timestamp, 1_000);
    assert_eq!(
      message.content,
      UserContent::Text("[heartbeat: every 10m run#0]\n\ncheck the mission".to_string())
    );
    let details = message.details.unwrap();
    assert_eq!(details["jobId"], "job-1");
    assert_eq!(details["schedule"], "every 10m");
    assert_eq!(details["status"], "active");
    assert_eq!(details["runCount"], 0);
    assert_eq!(details["nextRunAt"], "2026-09-22T00:10:00.000Z");
    assert!(details.get("lastRunAt").is_none());
    let delimited = crate::cron::AgentCronJob {
      schedule: crate::cron::AgentCronSchedule {
        kind: crate::cron::ScheduleKind::Cron,
        expression: "0 0,12:every[day]".to_string(),
        interval_ms: None,
      },
      ..job.clone()
    };
    let message = create_heartbeat_prompt_message(&delimited, 2_000);
    assert!(matches!(message.content, UserContent::Text(text)
                if text.starts_with("[heartbeat: 0 0 12 every day run#0]")));
    let repeat = crate::cron::AgentCronJob {
      last_run_at: Some("2026-09-22T00:10:00.000Z".to_string()),
      run_count: 1,
      ..job
    };
    let message = create_heartbeat_prompt_message(&repeat, 2_000);
    assert!(matches!(message.content, UserContent::Text(text)
                if text.starts_with("[heartbeat: every 10m run#1]")));
    let details = message.details.unwrap();
    assert_eq!(details["runCount"], 1);
    assert_eq!(details["lastRunAt"], "2026-09-22T00:10:00.000Z");
  }

  #[test]
  fn async_bash_completion_message_matches_the_ts_shape() {
    let bash = |pid, command: &str, exit_code| JobSettled::Bash {
      pid,
      command: command.to_owned(),
      exit_code,
      stopped_by: None,
    };
    let message = create_job_settled_message(&bash(4321, "sleep 12; echo RW_WAKE_DONE", 0), 1_000);
    assert_eq!(message.custom_type, "async_bash_completion");
    assert!(message.display);
    assert_eq!(message.timestamp, 1_000);
    assert_eq!(
            message.content,
            UserContent::Text(
                "[bash-done pid:4321 exit:0]\n\nResume your work using the result below.\n\nCommand: \"sleep 12; echo RW_WAKE_DONE\""
                    .to_string()
            )
        );
    let details = message.details.unwrap();
    assert_eq!(details["pid"], 4321);
    assert_eq!(details["command"], "sleep 12; echo RW_WAKE_DONE");
    assert_eq!(details["exitCode"], 0);
    let message = create_job_settled_message(&bash(11, "echo \"done\" && exit 2", 2), 2_000);
    assert_eq!(message.timestamp, 2_000);
    assert!(matches!(message.content, UserContent::Text(text)
            if text.starts_with("[bash-done pid:11 exit:2]\n\nResume your work using the result below.\n\nCommand: \"echo \\\"done\\\" && exit 2\"")));
    let details = message.details.unwrap();
    assert_eq!(details["exitCode"], 2);
  }

  #[test]
  fn a_stopped_bash_completion_names_its_stopper() {
    let settled = JobSettled::Bash {
      pid: 77,
      command: "python -m http.server 8774".to_owned(),
      exit_code: -15,
      stopped_by: Some(eukhe_types::job::BashStopper::Agent),
    };
    let message = create_job_settled_message(&settled, 3_000);
    assert_eq!(
            (message.content, message.details),
            (
                UserContent::Text(
                    "[bash-done pid:77 exit:-15 stopped-by:agent]\n\nResume your work using the result below.\n\nCommand: \"python -m http.server 8774\""
                        .to_string()
                ),
                Some(serde_json::json!({
                    "pid": 77,
                    "command": "python -m http.server 8774",
                    "exitCode": -15,
                    "stoppedBy": "agent",
                })),
            )
        );
  }

  #[test]
  fn a_settled_bash_row_previews_a_long_command() {
    let settled = JobSettled::Bash {
      pid: 99,
      command: "echo hi\necho there\necho again\necho more".to_owned(),
      exit_code: 0,
      stopped_by: None,
    };
    let message = create_job_settled_message(&settled, 3_000);
    assert_eq!(
            message.content,
            UserContent::Text(
                "[bash-done pid:99 exit:0]\n\nResume your work using the result below.\n\nCommand: \"echo hi ... (+3 more lines)\""
                    .to_string()
            )
        );
    assert_eq!(
      message
        .details
        .as_ref()
        .and_then(|d| d.get("command"))
        .cloned(),
      Some(serde_json::json!(
        "echo hi\necho there\necho again\necho more"
      ))
    );
  }

  #[test]
  fn a_settled_cell_row_carries_its_report_and_output() {
    let settled = JobSettled::Cell {
      job: eukhe_types::job::JobId::new("cell-1").expect("id"),
      status: eukhe_types::job::CellStatus::Ok,
      output: "slept\n42".to_owned(),
    };
    let message = create_job_settled_message(&settled, 3_000);
    assert_eq!(message.custom_type, JOB_SETTLED_CUSTOM_TYPE);
    assert_eq!(
            message.content,
            UserContent::Text("[job-settled job:cell-1 status:ok]\n\nResume your work using the result below.\n\nslept\n42".to_owned())
        );
    assert_eq!(
      message.details,
      Some(serde_json::json!({
          "job": "cell-1",
          "status": "ok",
          "outputBytes": 8,
          "outputLines": 2,
          "outputTruncated": false,
      }))
    );
  }

  #[test]
  fn a_long_settled_output_is_previewed_not_dumped() {
    let settled = JobSettled::Cell {
      job: eukhe_types::job::JobId::new("cell-2").expect("id"),
      status: eukhe_types::job::CellStatus::Ok,
      output: (0..40)
        .map(|turn| format!("turn {turn} output line"))
        .collect::<Vec<_>>()
        .join("\n"),
    };
    let message = create_job_settled_message(&settled, 4_000);
    let text = match &message.content {
      UserContent::Text(text) => text.clone(),
      UserContent::Blocks(_) => panic!("text content"),
    };
    assert!(text.starts_with("[job-settled job:cell-2 status:ok]"));
    assert!(text.contains("turn 0 output line"), "the head is kept");
    assert!(text.contains("turn 39 output line"), "the tail is kept");
    assert!(
      !text.contains("turn 20 output line"),
      "the middle is elided"
    );
    assert!(text.contains("earlier lines"));
    assert_eq!(
      message
        .details
        .as_ref()
        .and_then(|details| details["outputTruncated"].as_bool()),
      Some(true)
    );
  }

  #[test]
  fn a_single_oversized_utf8_output_line_is_bounded_at_character_boundaries() {
    let output = format!(
      "{}𐐀{}𐐀{}",
      "a".repeat(599),
      "b".repeat(596),
      "c".repeat(597)
    );
    let settled = JobSettled::Cell {
      job: eukhe_types::job::JobId::new("cell-3").expect("id"),
      status: eukhe_types::job::CellStatus::Ok,
      output,
    };

    let message = create_job_settled_message(&settled, 5_000);
    assert_eq!(
            message.content,
            UserContent::Text(format!(
                "[job-settled job:cell-3 status:ok]\n\nResume your work using the result below.\n\n{}\n... (604 bytes omitted, 1800 bytes total)\n{}",
                "a".repeat(599),
                "c".repeat(597),
            ))
        );
    assert_eq!(
      message.details,
      Some(serde_json::json!({
          "job": "cell-3",
          "status": "ok",
          "outputBytes": 1800,
          "outputLines": 1,
          "outputTruncated": true,
      }))
    );
  }

  #[test]
  fn bash_execution_becomes_user_text() {
    let bash = AgentMessage::BashExecution(eukhe_types::session::BashExecutionMessage {
      command: "cargo test".to_string(),
      output: "ok".to_string(),
      exit_code: Some(0),
      cancelled: false,
      omitted: None,
      artifact: None,
      timestamp: 0,
      exclude_from_context: None,
    });
    let converted = convert_to_llm(std::slice::from_ref(&bash));
    match &converted[0] {
      AgentMessage::User(user) => {
        assert!(user.content.text().starts_with("Ran `cargo test`"));
        assert!(user.content.text().contains("```"));
      }
      _ => panic!("expected user"),
    }
    let excluded = AgentMessage::BashExecution(eukhe_types::session::BashExecutionMessage {
      exclude_from_context: Some(true),
      command: "secret".to_string(),
      output: String::new(),
      exit_code: None,
      cancelled: false,
      omitted: None,
      artifact: None,
      timestamp: 0,
    });
    assert_eq!(convert_to_llm(std::slice::from_ref(&excluded)).len(), 0);
  }
}

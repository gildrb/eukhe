pub mod forward;
pub(crate) mod injected_prompt;
pub(crate) mod refinement;
pub(crate) mod render;
pub mod skill_invocation;

pub use skill_invocation::{skill_invocation_entries, SkillInvocationRow};

pub use injected_prompt::{
  ContinuationOrigin, InjectedPromptKind, InjectedPromptRow, RuleInjection, RuleInjectionReason,
};

use crate::preferences::theme::ThemeColor;
use crate::transcript::chat::{ChatEntry, StatusKind};
use eukhe_types::ai::{UserContent, UserContentBlock};
use eukhe_types::custom_type::CustomType;
use eukhe_types::job::BashStopper;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentMessageDirection {
  Received,
  Sent,
  Queued,
}

pub(crate) const AGENT_MESSAGE_LABEL: &str = "Agent message";

#[derive(Debug, Clone, PartialEq)]
pub struct AgentMessageRow {
  pub direction: AgentMessageDirection,
  pub counterpart: String,
  pub message: String,
  pub forward: Option<forward::Forward>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShellCompletionRow {
  pub pid: Option<i64>,
  pub exit_code: Option<i64>,
  pub stopped_by: Option<BashStopper>,
  pub content: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RefinementOutcomeRow {
  pub header: String,
  pub summary: String,
  pub meta: String,
  pub edits: Vec<RefinementEditRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RefinementEditRow {
  pub label: Vec<LabelPart>,
  pub reason: Option<String>,
  pub fields: Vec<EditField>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LabelPart {
  pub text: String,
  pub color: Option<ThemeColor>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditField {
  pub label: String,
  pub value: Vec<String>,
  pub change: Option<(Vec<String>, Vec<String>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CustomPanelRow {
  pub custom_type: String,
  pub content: String,
}

#[must_use]
pub fn custom_message_entries(
  custom_type: &CustomType,
  content: &UserContent,
  display: bool,
  details: Option<&Value>,
) -> Vec<ChatEntry> {
  custom_message_entry(custom_type, content, display, details).map_or_default(|entry| vec![entry])
}

pub(crate) fn custom_message_entry(
  custom_type: &CustomType,
  content: &UserContent,
  display: bool,
  details: Option<&Value>,
) -> Option<ChatEntry> {
  if let Some(row) = injected_prompt::injected_row(custom_type, content, details) {
    return Some(ChatEntry::InjectedPrompt(Box::new(row)));
  }
  if !display {
    return None;
  }
  let details = details.unwrap_or(&Value::Null);
  let text = || crate::transcript::snapshot::content_text(content);
  let field = |key: &str| details.get(key).and_then(Value::as_str);
  let panel = || generic_panel_entry(custom_type, content);
  let prompt = |kind| {
    ChatEntry::InjectedPrompt(Box::new(InjectedPromptRow {
      kind,
      body: Some(custom_content_text(content)),
    }))
  };
  Some(match custom_type {
    CustomType::SessionSlashCommand | CustomType::SessionSlashCommandResult => {
      slash_row_entry(content, custom_type, details)
    }
    CustomType::CompactionOutcome => compaction_outcome_entry(content, details),
    CustomType::ProviderRetryOutcome => {
      let mut text = text();
      let kind = if details.get("success").and_then(Value::as_bool) == Some(true) {
        StatusKind::Info
      } else {
        if let Some(report) =
          crate::transcript::error_summary::failure_report(&text, field("provider"))
        {
          text.push_str(crate::render::glyphs::SEP);
          text.push_str(&report);
        }
        StatusKind::Error
      };
      ChatEntry::Status { text, kind }
    }
    CustomType::ModelPromptError
    | CustomType::KernelUnavailable
    | CustomType::OutputLimitNotice
    | CustomType::SpawnFailedNotice => ChatEntry::Status {
      text: text(),
      kind: StatusKind::Warning,
    },
    CustomType::WorkerRestartNotice => ChatEntry::Status {
      text: format!("{} Error: {}", crate::render::glyphs::WARN, text()),
      kind: StatusKind::Error,
    },
    CustomType::RefinementOutcome => refinement::refinement_outcome_entry(content, details),
    CustomType::AgentMessage => agent_message_entry(content, details).unwrap_or_else(panel),
    CustomType::AgentReply => {
      field("from")
        .zip(field("message"))
        .map_or_else(panel, |(from, text)| {
          ChatEntry::Swarm(Box::new(crate::agents::swarm_block::SwarmRow::Reply {
            from: from.to_string(),
            text: text.to_string(),
          }))
        })
    }
    CustomType::AsyncBashCompletion => {
      ChatEntry::ShellCompletion(Box::new(shell_completion_row(content, details)))
    }
    CustomType::JobSettled => ChatEntry::Status {
      text: text().lines().next().unwrap_or_default().to_owned(),
      kind: StatusKind::Info,
    },
    CustomType::HeartbeatPrompt => prompt(InjectedPromptKind::Heartbeat {
      schedule: field("schedule").map(str::to_string),
    }),
    CustomType::GoalContext => prompt(InjectedPromptKind::Goal {
      kind: field("kind").map(str::to_string),
      objective: field("objective").map(str::to_string),
    }),
    CustomType::IpythonStateRestored => ChatEntry::InjectedPrompt(Box::new(InjectedPromptRow {
      kind: InjectedPromptKind::KernelRestored {
        restored: details.get("restored").and_then(Value::as_bool) != Some(false),
      },
      body: None,
    })),
    CustomType::PythonSkillsUnavailable => prompt(InjectedPromptKind::PythonSkillsUnavailable {
      skills: details
        .get("skills")
        .and_then(Value::as_array)
        .map_or_default(|names| {
          names
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
        }),
    }),
    CustomType::RlmChildFailure | CustomType::RlmChildTerminalNotice => {
      ChatEntry::AgentMessage(Box::new(rlm_child_status_row(content, details)))
    }
    CustomType::Other(_) => panel(),
  })
}

fn generic_panel_entry(custom_type: &CustomType, content: &UserContent) -> ChatEntry {
  ChatEntry::CustomPanel(Box::new(CustomPanelRow {
    custom_type: custom_type.as_str().to_string(),
    content: custom_content_text(content),
  }))
}

fn slash_row_entry(content: &UserContent, custom_type: &CustomType, details: &Value) -> ChatEntry {
  let content_is_text = match content {
    UserContent::Text(_) => true,
    UserContent::Blocks(blocks) => match blocks.as_slice() {
      [UserContentBlock::Text(_)] => true,
      [UserContentBlock::Raw(raw)] => raw.get("type").is_none(),
      [] | [UserContentBlock::Image(_)] | [_, _, ..] => false,
    },
  };
  let malformed = || ChatEntry::User {
    text: "[Malformed session command message]".to_string(),
  };
  if !content_is_text {
    return malformed();
  }
  let text = crate::transcript::snapshot::content_text(content);
  if *custom_type == CustomType::SessionSlashCommand {
    let valid = details.get("command").is_some_and(|command| {
      command.get("name").is_some()
        && command.get("args").is_some()
        && command.get("text").is_some()
    });
    if !valid {
      return malformed();
    }
    ChatEntry::SlashCommand { text }
  } else {
    let kind = match details.get("severity").map(Severity::deserialize) {
      Some(Ok(Severity::Error)) => StatusKind::Error,
      Some(Ok(Severity::Warning)) => StatusKind::Warning,
      Some(Ok(Severity::Info) | Err(_)) | None => StatusKind::Info,
    };
    ChatEntry::Status { text, kind }
  }
}

fn compaction_outcome_entry(content: &UserContent, details: &Value) -> ChatEntry {
  let outcome = CompactionOutcome::deserialize(details).ok();
  match (content, outcome) {
    (UserContent::Text(text), Some(CompactionOutcome { outcome, .. })) => ChatEntry::Status {
      text: text.clone(),
      kind: match outcome {
        CompactionVerdict::Skipped => StatusKind::Warning,
        CompactionVerdict::Cancelled | CompactionVerdict::Failed => StatusKind::Error,
      },
    },
    (UserContent::Text(_) | UserContent::Blocks(_), _) => ChatEntry::Status {
      text: "[Malformed compaction outcome message]".to_string(),
      kind: StatusKind::Error,
    },
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Severity {
  Info,
  Warning,
  Error,
}

#[derive(Deserialize)]
struct CompactionOutcome {
  #[serde(rename = "reason")]
  _reason: CompactionReason,
  outcome: CompactionVerdict,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum CompactionReason {
  Threshold,
  Overflow,
  Requested,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum CompactionVerdict {
  Skipped,
  Cancelled,
  Failed,
}

fn agent_message_entry(content: &UserContent, details: &Value) -> Option<ChatEntry> {
  let forward = forward::Forward::from_details(details);
  let (fallback, message) = if forward.is_some() {
    ("main", custom_content_text(content))
  } else {
    details.get("id").and_then(Value::as_str)?;
    let message = details.get("message").and_then(Value::as_str)?;
    ("unknown", message.to_string())
  };
  let from = details.get("from").unwrap_or(&Value::Null);
  let counterpart = ["sessionName", "activeSessionId", "clientId", "sessionId"]
    .into_iter()
    .find_map(|key| {
      from
        .get(key)
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
    })
    .unwrap_or(fallback);
  Some(ChatEntry::AgentMessage(Box::new(AgentMessageRow {
    direction: AgentMessageDirection::Received,
    counterpart: counterpart.to_string(),
    message,
    forward,
  })))
}

fn rlm_child_status_row(content: &UserContent, details: &Value) -> AgentMessageRow {
  let text = custom_content_text(content);
  AgentMessageRow {
    direction: AgentMessageDirection::Received,
    counterpart: rlm_child_session_name(details),
    message: text,
    forward: None,
  }
}

fn rlm_child_session_name(details: &Value) -> String {
  details
    .get("sessionName")
    .and_then(Value::as_str)
    .filter(|name| !name.is_empty())
    .map_or_else(|| "unknown".to_string(), str::to_string)
}

fn shell_completion_row(content: &UserContent, details: &Value) -> ShellCompletionRow {
  let pid = details.get("pid").and_then(Value::as_i64);
  let command = details.get("command").and_then(Value::as_str);
  let exit_code = details.get("exitCode").and_then(Value::as_i64);
  let stopped_by = details
    .get("stoppedBy")
    .map(BashStopper::deserialize)
    .transpose();
  let valid = pid.is_some_and(|pid| pid > 0) && command.is_some() && exit_code.is_some();
  match (valid, stopped_by) {
    (true, Ok(stopped_by)) => ShellCompletionRow {
      pid,
      exit_code,
      stopped_by,
      content: custom_content_text(content),
    },
    (false, _) | (true, Err(_)) => ShellCompletionRow {
      pid: None,
      exit_code: None,
      stopped_by: None,
      content: match content {
        UserContent::Text(text) => text.clone(),
        UserContent::Blocks(blocks) => serde_json::to_string(blocks).unwrap_or_default(),
      },
    },
  }
}

pub(crate) fn custom_content_text(content: &UserContent) -> String {
  match content {
    UserContent::Text(text) => text.clone(),
    UserContent::Blocks(blocks) => blocks
      .iter()
      .map(|block| match block {
        UserContentBlock::Text(text) => text.text.as_ref(),
        UserContentBlock::Image(_) | UserContentBlock::Raw(_) => "[image]",
      })
      .collect::<Vec<_>>()
      .join("\n"),
  }
}

#[cfg(test)]
mod tests;

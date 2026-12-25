pub mod forward;
pub(crate) mod injected_prompt;
pub(crate) mod refinement;
pub(crate) mod render;
pub mod skill_invocation;

pub use skill_invocation::{skill_invocation_entries, SkillInvocationRow};

pub use injected_prompt::{
  ContinuationOrigin, InjectedPromptKind, InjectedPromptRow, RuleInjection, RuleInjectionReason,
};

use crate::chat::{ChatEntry, StatusKind};
use crate::theme::ThemeColor;
use eukhe_types::ai::{UserContent, UserContentBlock};
use eukhe_types::custom_type::CustomType;
use eukhe_types::job::BashStopper;
use serde::Deserialize;
use serde_json::Value;

/// Which agent-message side a row renders: the received notice of the
/// transcript custom-message rows (TS `AgentMessageComponent`), or the
/// sent/queued receipts of the python cell output (TS
/// `renderSentAgentMessages`). The variants carry no label of their own:
/// the operator's 2026-09-25 arrow directive folds the direction word into
/// the viewer-relative arrow (received `down`, sent/queued `up`) that renders
/// next to the shared `AGENT_MESSAGE_LABEL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentMessageDirection {
  /// The transcript custom-message rows (this chat received the mail).
  Received,
  /// A delivered receipt in python cell output.
  Sent,
  /// An undelivered receipt in python cell output.
  Queued,
}

/// The summary-line label (the operator's 2026-09-25 arrow directive: the
/// `received`/`sent`/`queued` word folds into the viewer-relative arrow,
/// so every direction carries the same label).
pub(crate) const AGENT_MESSAGE_LABEL: &str = "Agent message";

/// One agent-message summary row:
/// `mail Agent message * <arrow> <counterpart>` plus the guttered body when
/// expanded (TS `AgentMessageComponent` for received rows; the sent/queued
/// directions feed the python cell receipt rows). The `mail` mail envelope
/// is the row's icon -- a sanctioned divergence (Kevin directive 2026-09-24)
/// from the TS `*` diamond; the TS side is expected to adopt the same
/// glyph. The collapsed row carries no body preview (the operator's
/// 2026-09-25 directive: display only `Agent message`, the viewer-relative
/// arrow, and the counterpart agent's name).
#[derive(Debug, Clone, PartialEq)]
pub struct AgentMessageRow {
  /// Which side renders: it drives the viewer-relative arrow (`up`
  /// sent/queued, `down` received).
  pub direction: AgentMessageDirection,
  /// The counterpart agent's display name (session name, then the id
  /// fallbacks, then `unknown`): the other end of the mail the row
  /// summarizes. The `to`/`from` word and the relationship word fold
  /// into the arrow and never render (the operator's 2026-09-25
  /// directive).
  pub counterpart: String,
  /// `details.message` (the body shown expanded; never a collapsed
  /// preview).
  pub message: String,
  /// What main forwarded the worker (`details.deliveryKind`): the row
  /// names the kind and always shows the user's words and main's note.
  pub forward: Option<forward::Forward>,
}

/// One background-shell completion row (TS `ShellCompletionComponent`,
/// standalone form: the completion attaches to a tool card only in the TS
/// live path, which the Rust engine does not emit).
#[derive(Debug, Clone, PartialEq)]
pub struct ShellCompletionRow {
  pub pid: Option<i64>,
  pub exit_code: Option<i64>,
  /// `details.stoppedBy`: who stopped the command (its nonzero exit is
  /// that stop, not a failure).
  pub stopped_by: Option<BashStopper>,
  /// Raw content (`[bash-done pid:N exit:M] ...`).
  pub content: String,
}

/// One refinement outcome row (TS `RefinementOutcomeMessageComponent`).
#[derive(Debug, Clone, PartialEq)]
pub struct RefinementOutcomeRow {
  /// `* <header>` (`Harness refined` or the full outcome line).
  pub header: String,
  /// Summary text (collapsed: two-line clamp).
  pub summary: String,
  /// `<outcome> * Refinement <id> * <scope>[ * rollback of <id>]` (dim).
  pub meta: String,
  pub edits: Vec<RefinementEditRow>,
}

/// One applied-edit section of a refinement outcome.
#[derive(Debug, Clone, PartialEq)]
pub struct RefinementEditRow {
  /// Label spans: the verb (or the whole failed line) carries its color.
  pub label: Vec<LabelPart>,
  pub reason: Option<String>,
  /// Expanded detail fields (label + plain value or removed/added change).
  pub fields: Vec<EditField>,
}

/// One label span: text plus an optional theme color.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelPart {
  pub text: String,
  pub color: Option<ThemeColor>,
}

/// One edit field (TS `EditFieldRows`): plain value rows or a -/+ change.
#[derive(Debug, Clone, PartialEq)]
pub struct EditField {
  pub label: String,
  pub value: Vec<String>,
  pub change: Option<(Vec<String>, Vec<String>)>,
}

/// One generic custom row (TS `CustomMessageComponent`, after #2779's one
/// shared layout): the bold `[<customType>]` label header with the
/// guttered markdown body in `customMessageText`. Every display-true
/// custom type without a dedicated component renders this way (e.g.
/// `autonomous_status`).
#[derive(Debug, Clone, PartialEq)]
pub struct CustomPanelRow {
  pub custom_type: String,
  pub content: String,
}

/// The transcript entries for one `custom`-role message, mirroring the TS
/// dispatch order: slash rows, compaction and refinement outcomes, agent
/// messages (the received agent-message rows and the RLM child status
/// notices, the same class), shell completions, injected prompts, then the
/// generic panel. Non-display rows render nothing, except an engine
/// continuation on the allow-list: its labelled injected row.
#[must_use]
pub fn custom_message_entries(
  custom_type: &CustomType,
  content: &UserContent,
  display: bool,
  details: Option<&Value>,
) -> Vec<ChatEntry> {
  custom_message_entry(custom_type, content, display, details).map_or_default(|entry| vec![entry])
}

/// A custom message contributes at most one row, both live and on replay.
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
  let text = || crate::snapshot::content_text(content);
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
        if let Some(report) = crate::error_summary::failure_report(&text, field("provider")) {
          text.push_str(crate::glyphs::SEP);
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
      text: format!("{} Error: {}", crate::glyphs::WARN, text()),
      kind: StatusKind::Error,
    },
    CustomType::RefinementOutcome => refinement::refinement_outcome_entry(content, details),
    CustomType::AgentMessage => agent_message_entry(content, details).unwrap_or_else(panel),
    // An agent's answer to the user's `@name` message: the
    // `name -> you` family row (first line; full text at Detail::All).
    CustomType::AgentReply => {
      field("from")
        .zip(field("message"))
        .map_or_else(panel, |(from, text)| {
          ChatEntry::Swarm(Box::new(crate::swarm_block::SwarmRow::Reply {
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
    // The kernel-state row stays header-only (TS keeps
    // `ipython_state_restored` header-only).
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

/// TS `CustomMessageComponent` fallthrough: the `[<customType>]` guttered
/// panel row.
fn generic_panel_entry(custom_type: &CustomType, content: &UserContent) -> ChatEntry {
  ChatEntry::CustomPanel(Box::new(CustomPanelRow {
    custom_type: custom_type.as_str().to_string(),
    content: custom_content_text(content),
  }))
}

/// The session-command echo/result rows: the echo decodes to the
/// user-block slash row (the typed command IS user input); the result
/// row decodes to the status-row class with the severity's tone.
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
  let text = crate::snapshot::content_text(content);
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

/// TS `isCompactionOutcomeMessage` envelope: content string + a known
/// reason/outcome pair; anything else is the malformed notice.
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

/// A session-command result's tone (`details.severity`); anything else
/// renders as info.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Severity {
  Info,
  Warning,
  Error,
}

/// TS `isCompactionOutcomeMessage`'s reason/outcome pair.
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

/// TS `isAgentSessionMessage`: string `details.id` + string
/// `details.message` (no emptiness check); anything else is not an
/// agent-message row and the dispatch falls through to the generic box.
fn agent_message_entry(content: &UserContent, details: &Value) -> Option<ChatEntry> {
  let forward = forward::Forward::from_details(details);
  // A forward from main (`details.deliveryKind`): the user's words ride
  // `details.userMessages`, so the row needs no `id`/`message` pair.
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

/// One RLM child status notice (`rlm_child_terminal_notice` /
/// `rlm_child_failure`) as the subagent-mail row: the child that exited is
/// the mail's counterpart, the notice text is the body (the full content,
/// header included, so the outcome wording rides intact).
fn rlm_child_status_row(content: &UserContent, details: &Value) -> AgentMessageRow {
  let text = custom_content_text(content);
  AgentMessageRow {
    direction: AgentMessageDirection::Received,
    counterpart: rlm_child_session_name(details),
    message: text,
    forward: None,
  }
}

/// The child's session name: the `sessionName` details key, else the
/// agent-message row's `unknown`.
fn rlm_child_session_name(details: &Value) -> String {
  details
    .get("sessionName")
    .and_then(Value::as_str)
    .filter(|name| !name.is_empty())
    .map_or_else(|| "unknown".to_string(), str::to_string)
}

/// TS `readShellCompletion` + `ShellCompletionComponent.render`: a valid
/// completion needs an object details block with a positive-integer `pid`,
/// a string `command`, an integer `exitCode`, and a `stoppedBy` that is
/// absent or a known stopper; anything else renders the default finished
/// row. The expanded raw text follows the same validity:
/// `shellCompletionText` for a valid completion (content string or text
/// blocks joined with newlines, images as `[image]`), the content string or
/// its JSON form otherwise.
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

/// TS `readCustomText`: content string or blocks joined with newlines
/// (text blocks keep their text, every non-text block renders `[image]`).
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
#[path = "custom_message_tests.rs"]
mod tests;

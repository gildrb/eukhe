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
mod tests {
  use super::*;
  use crate::{Line, Span};
  use serde_json::json;

  pub(super) fn decoded(message: &serde_json::Value) -> Vec<ChatEntry> {
    let mut message = message.clone();
    message["timestamp"] = json!(0);
    let message: eukhe_types::session::CustomMessage =
      serde_json::from_value(message).expect("custom fixture decodes");
    custom_message_entries(
      &CustomType::parse(&message.custom_type),
      &message.content,
      message.display,
      message.details.as_ref(),
    )
  }

  #[test]
  fn an_agent_reply_decodes_to_the_family_row() {
    let message = json!({
        "role": "custom", "customType": "agent_reply", "display": true,
        "content": "[agent-reply from alpha]\n\nI reported 42.",
        "details": { "id": "r1", "from": "alpha", "message": "I reported 42." },
    });
    assert_eq!(
      decoded(&message),
      vec![ChatEntry::Swarm(Box::new(
        crate::swarm_block::SwarmRow::Reply {
          from: "alpha".to_string(),
          text: "I reported 42.".to_string(),
        }
      ))]
    );
  }

  #[test]
  fn non_display_rows_render_nothing() {
    for custom_type in [
      "harness_digest",
      "refinement_notice",
      "eukhe.worker_recovery",
      "agent_message",
      "goal_prompt",
    ] {
      let entries = decoded(&json!({
          "role": "custom",
          "customType": custom_type,
          "content": "kept out of the transcript",
          "display": false,
          "details": { "id": "agentmsg_1", "message": "body" },
      }));
      assert!(entries.is_empty(), "{custom_type} rendered {entries:?}");
    }
  }

  #[test]
  fn hidden_continuations_decode_to_labelled_rows() {
    for (custom_type, origin, kind) in [
      (
        "director_continuation",
        ContinuationOrigin::Director,
        json!({ "kind": "director" }),
      ),
      (
        "autonomous_continuation",
        ContinuationOrigin::Autonomous,
        json!({ "kind": "autonomous", "nudge": "gateFailed" }),
      ),
      (
        "quota_resume",
        ContinuationOrigin::QuotaResume,
        json!({ "kind": "quotaResume" }),
      ),
      (
        "compaction_resume",
        ContinuationOrigin::CompactionResume,
        json!({ "kind": "compactionResume" }),
      ),
    ] {
      let entries = decoded(&json!({
          "role": "custom",
          "customType": custom_type,
          "content": [{ "type": "text", "text": "Continue the task." }],
          "display": false,
          "details": { "origin": kind },
      }));
      assert_eq!(
        entries,
        vec![ChatEntry::InjectedPrompt(Box::new(InjectedPromptRow {
          kind: InjectedPromptKind::Continuation { origin },
          body: Some("Continue the task.".to_string()),
        }))],
        "{custom_type}"
      );
    }
  }

  #[test]
  fn hidden_rule_injections_decode_to_visible_rows() {
    let content = "<system-interrupt reason=\"rule_violation\" rule=\"no-rubber-stamp\" trigger=\"rubber stamp\" where=\"text\">\nOutput interrupted.\n\nName the invariant.\n</system-interrupt>";
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "ttsr-injection",
        "content": content,
        "display": false,
        "details": { "rules": ["no-rubber-stamp"], "previous": [] },
    }));
    assert_eq!(
      entries,
      vec![ChatEntry::InjectedPrompt(Box::new(InjectedPromptRow {
        kind: InjectedPromptKind::RuleInjection {
          rules: vec![RuleInjection {
            rule: "no-rubber-stamp".to_string(),
            reason: Some(RuleInjectionReason::Interrupted),
            trigger: Some("rubber stamp".to_string()),
            location: Some("text".to_string()),
            body: "Output interrupted.\n\nName the invariant.".to_string(),
          }],
        },
        body: None,
      }))]
    );
  }

  #[test]
  fn bookkeeping_types_render_the_generic_box_when_displayed() {
    for custom_type in [
      "harness_digest",
      "refinement_notice",
      "eukhe.worker_recovery",
      "ipython_state",
      "thread_goal_state",
    ] {
      let entries = decoded(&json!({
          "role": "custom",
          "customType": custom_type,
          "content": "digest",
          "display": true,
      }));
      assert!(
        matches!(
            entries.as_slice(),
            [ChatEntry::CustomPanel(row)]
                if row.custom_type == custom_type
                    && row.content == "digest"
        ),
        "{custom_type} rendered {entries:?}"
      );
    }
  }

  #[test]
  fn the_loop_notice_renders_the_generic_panel() {
    let text = "Loop condition `test -f done` is now satisfied. Loop mode disabled.";
    assert_eq!(
      decoded(&json!({
          "role": "custom",
          "customType": "eukhe.loop",
          "content": text,
          "display": true,
          "details": { "end": "satisfied" },
      })),
      vec![ChatEntry::CustomPanel(Box::new(CustomPanelRow {
        custom_type: "eukhe.loop".to_string(),
        content: text.to_string(),
      }))]
    );
  }

  #[test]
  fn agent_message_decodes_counterpart_and_body() {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "agent_message",
        "content": "[agent-message from child:model-probe]\n\nready",
        "display": true,
        "details": {
            "id": "agentmsg_1",
            "message": "ready",
            "from": {
                "sessionName": "model-probe",
                "sessionId": "sess-1",
                "activeSessionId": "aaa111",
                "runtimeKind": "subagent",
            },
            "fromRelationship": "child",
        },
    }));
    let [ChatEntry::AgentMessage(row)] = entries.as_slice() else {
      panic!("agent message row: {entries:?}");
    };
    assert_eq!(row.counterpart, "model-probe");
    assert_eq!(row.message, "ready");
  }

  #[test]
  fn agent_message_counterpart_falls_back_to_ids() {
    let base = |from: serde_json::Value| {
      decoded(&json!({
          "role": "custom",
          "customType": "agent_message",
          "content": "[agent-message from x]\n\nhi",
          "display": true,
          "details": {
              "id": "agentmsg_2",
              "message": "hi",
              "from": from,
              "fromRelationship": "child",
          },
      }))
    };
    let entry = |entries: Vec<ChatEntry>| match entries.as_slice() {
      [ChatEntry::AgentMessage(row)] => row.counterpart.clone(),
      other => panic!("agent message row: {other:?}"),
    };
    assert_eq!(
      entry(base(
        json!({ "activeSessionId": "aaa111", "sessionId": "s1" })
      )),
      "aaa111"
    );
    assert_eq!(
      entry(base(json!({ "clientId": "client-9", "sessionId": "s1" }))),
      "client-9"
    );
    assert_eq!(entry(base(json!({ "sessionId": "s1" }))), "s1");
    assert_eq!(entry(base(json!(null))), "unknown");
    assert_eq!(
      entry(base(json!({ "sessionName": "model-probe" }))),
      "model-probe"
    );
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "agent_message",
        "content": "[agent-message from x]",
        "display": true,
        "details": { "id": 1, "message": null },
    }));
    assert!(matches!(entries.as_slice(), [ChatEntry::CustomPanel(_)]));
  }

  #[test]
  fn injected_prompt_kinds_decode() {
    let heartbeat = decoded(&json!({
        "role": "custom",
        "customType": "heartbeat_prompt",
        "content": "[heartbeat: every 10m run#0]\n\nnudge",
        "display": true,
        "details": { "jobId": "j1", "schedule": "every 10m", "runCount": 0 },
    }));
    assert!(matches!(
        heartbeat.as_slice(),
        [ChatEntry::InjectedPrompt(boxed)]
            if matches!(boxed.kind, InjectedPromptKind::Heartbeat { ref schedule }
                if schedule.as_deref() == Some("every 10m"))
    ));
    let goal = decoded(&json!({
        "role": "custom",
        "customType": "goal_context",
        "content": "[goal: continuation]",
        "display": true,
        "details": { "kind": "continuation", "objective": "ship it" },
    }));
    assert!(matches!(
        goal.as_slice(),
        [ChatEntry::InjectedPrompt(boxed)]
            if matches!(&boxed.kind,
                InjectedPromptKind::Goal { kind, objective }
                    if kind.as_deref() == Some("continuation")
                        && objective.as_deref() == Some("ship it"))
    ));
    let restored = decoded(&json!({
        "role": "custom",
        "customType": "ipython_state_restored",
        "content": "[python-state-restored]",
        "display": true,
        "details": { "restored": false },
    }));
    assert!(matches!(
        restored.as_slice(),
        [ChatEntry::InjectedPrompt(boxed)]
            if matches!(boxed.kind, InjectedPromptKind::KernelRestored { restored: false })
    ));
    let restored = decoded(&json!({
        "role": "custom",
        "customType": "ipython_state_restored",
        "content": "[python-state-restored]",
        "display": true,
        "details": { "restored": true },
    }));
    assert!(matches!(
        restored.as_slice(),
        [ChatEntry::InjectedPrompt(boxed)] if boxed.body.is_none()
    ));
  }

  #[test]
  fn rlm_child_notice_rows_decode_to_the_agent_message_class() {
    let notices = [
      (
        "rlm_child_failure",
        "[child-failed child:lane]\n\nboom",
        json!({ "childId": "sub-1", "sessionName": "lane", "error": "boom" }),
      ),
      (
        "rlm_child_terminal_notice",
        "[child-exited: no-reply child:lane]\n\nLast assistant text: done",
        json!({ "childId": "sub-2", "sessionName": "lane", "kind": "completed_without_reply" }),
      ),
      (
        "rlm_child_terminal_notice",
        "[child-exited: cancelled child:cancel-worker]\n\nDeleted by parent",
        json!({ "childId": "sub-3", "sessionName": "cancel-worker", "kind": "cancelled", "reason": "Deleted by parent" }),
      ),
    ];
    for (custom_type, content, details) in notices {
      let entries = decoded(&json!({
          "role": "custom",
          "customType": custom_type,
          "content": content,
          "display": true,
          "details": details,
      }));
      let row = match entries.as_slice() {
        [ChatEntry::AgentMessage(row)] => row,
        other => panic!("{custom_type} must decode to the agent-message class: {other:?}"),
      };
      assert_eq!(row.direction, AgentMessageDirection::Received);
      assert_eq!(row.counterpart, details["sessionName"]);
      assert_eq!(row.message, content);
      assert!(
        !matches!(
          entries.as_slice(),
          [ChatEntry::InjectedPrompt(_) | ChatEntry::User { .. }]
        ),
        "{custom_type} must not render as a turn-prompt/user row"
      );
    }
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "rlm_child_failure",
        "content": "[child-failed child:legacy-worker]\n\nspawn failed",
        "display": true,
        "details": serde_json::Value::Null,
    }));
    assert!(matches!(
        entries.as_slice(),
        [ChatEntry::AgentMessage(row)]
            if row.counterpart == "unknown"
                && row.message == "[child-failed child:legacy-worker]\n\nspawn failed"
    ));
  }

  #[test]
  fn python_skills_unavailable_row_decodes() {
    let unavailable = decoded(&json!({
        "role": "custom",
        "customType": "python_skills_unavailable",
        "content": "[python-skills-unavailable]\n\n- lookup: No module named 'lookup'",
        "display": true,
        "details": { "skills": ["lookup", "edit"] },
    }));
    assert!(matches!(
        unavailable.as_slice(),
        [ChatEntry::InjectedPrompt(boxed)]
            if matches!(&boxed.kind,
                InjectedPromptKind::PythonSkillsUnavailable { skills }
                    if skills == &vec!["lookup".to_string(), "edit".to_string()])
                && boxed.body.as_deref() == Some("[python-skills-unavailable]\n\n- lookup: No module named 'lookup'")
    ));
  }

  #[test]
  fn model_prompt_error_row_is_a_warning_status_line() {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "model_prompt_error",
        "content": "[model-prompt-error]\n\nPer-model system prompt additions were not applied:\n- /x/model-prompts.toml: bad TOML",
        "display": true,
    }));
    assert!(
      matches!(
          entries.as_slice(),
          [ChatEntry::Status { text, kind: crate::chat::StatusKind::Warning }]
              if text.contains("[model-prompt-error]")
      ),
      "entries: {entries:?}"
    );
  }

  #[test]
  fn a_stored_kernel_unavailable_row_is_a_warning_status_line() {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "kernel_unavailable",
        "content": "The Python kernel is not installed, so this session has no `python` tool; the other tools work.",
        "display": true,
    }));
    assert!(
      matches!(
          entries.as_slice(),
          [ChatEntry::Status { text, kind: crate::chat::StatusKind::Warning }]
              if text.starts_with("The Python kernel is not installed")
      ),
      "entries: {entries:?}"
    );
  }

  #[test]
  fn output_limit_row_is_a_warning_status_line() {
    let text = "Response hit the elpis/qwen3.8-27b output limit (4096 tokens) and was truncated.";
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "eukhe.output_limit",
        "content": text,
        "display": true,
    }));
    assert_eq!(
      entries,
      vec![ChatEntry::Status {
        text: text.to_owned(),
        kind: crate::chat::StatusKind::Warning,
      }]
    );
  }
  #[test]
  fn shell_completion_decodes_details() {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "async_bash_completion",
        "content": "[bash-done pid:4371 exit:0]\n\nCommand: \"ls\"",
        "display": true,
        "details": { "pid": 4371, "command": "ls", "exitCode": 0 },
    }));
    assert!(matches!(
        entries.as_slice(),
        [ChatEntry::ShellCompletion(row)]
            if row.pid == Some(4371) && row.exit_code == Some(0)
    ));
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "async_bash_completion",
        "content": [{ "type": "text", "text": "[bash-done]" }],
        "display": true,
        "details": { "pid": -1, "exitCode": 3 },
    }));
    assert!(matches!(
        entries.as_slice(),
        [ChatEntry::ShellCompletion(row)]
            if row.pid.is_none() && row.exit_code.is_none()
    ));
  }

  #[test]
  fn shell_completion_decodes_its_stopper() {
    let stopped = |stopper: serde_json::Value| {
      decoded(&json!({
          "role": "custom",
          "customType": "async_bash_completion",
          "content": "[bash-done pid:12 exit:-15 stopped-by:agent]",
          "display": true,
          "details": { "pid": 12, "command": "sleep 30", "exitCode": -15, "stoppedBy": stopper },
      }))
    };
    assert_eq!(
      stopped(json!("agent")),
      vec![ChatEntry::ShellCompletion(Box::new(ShellCompletionRow {
        pid: Some(12),
        exit_code: Some(-15),
        stopped_by: Some(BashStopper::Agent),
        content: "[bash-done pid:12 exit:-15 stopped-by:agent]".to_string(),
      }))]
    );
    assert_eq!(
      stopped(json!("someone")),
      vec![ChatEntry::ShellCompletion(Box::new(ShellCompletionRow {
        pid: None,
        exit_code: None,
        stopped_by: None,
        content: "[bash-done pid:12 exit:-15 stopped-by:agent]".to_string(),
      }))]
    );
  }

  #[test]
  fn agent_message_accepts_empty_string_details() {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "agent_message",
        "content": "[agent-message from x]",
        "display": true,
        "details": { "id": "", "message": "" },
    }));
    assert!(matches!(entries.as_slice(), [ChatEntry::AgentMessage(_)]));
  }

  #[test]
  fn compaction_outcome_maps_to_status_rows() {
    let skipped = decoded(&json!({
        "role": "custom",
        "customType": "compaction_outcome",
        "content": "Compaction skipped: below threshold",
        "display": true,
        "details": { "reason": "threshold", "outcome": "skipped" },
    }));
    assert_eq!(
      skipped,
      vec![ChatEntry::Status {
        text: "Compaction skipped: below threshold".to_string(),
        kind: StatusKind::Warning,
      }]
    );
    let failed = decoded(&json!({
        "role": "custom",
        "customType": "compaction_outcome",
        "content": "Compaction failed",
        "display": true,
        "details": { "reason": "requested", "outcome": "failed" },
    }));
    assert_eq!(
      failed,
      vec![ChatEntry::Status {
        text: "Compaction failed".to_string(),
        kind: StatusKind::Error,
      }]
    );
    let malformed = decoded(&json!({
        "role": "custom",
        "customType": "compaction_outcome",
        "content": "Compaction?",
        "display": true,
        "details": { "reason": "wat" },
    }));
    assert_eq!(
      malformed,
      vec![ChatEntry::Status {
        text: "[Malformed compaction outcome message]".to_string(),
        kind: StatusKind::Error,
      }]
    );
  }

  #[test]
  fn unknown_displayed_types_render_the_generic_box() {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": "autonomous_status",
        "content": "[autonomous-status: on]",
        "display": true,
        "details": { "enabled": true },
    }));
    assert!(matches!(
        entries.as_slice(),
        [ChatEntry::CustomPanel(row)]
            if row.custom_type == "autonomous_status"
                && row.content == "[autonomous-status: on]"
    ));
  }

  fn plain_rows(rows: &[Line]) -> Vec<String> {
    rows
      .iter()
      .map(|row| {
        row
          .iter()
          .map(|span| span.content.as_str())
          .collect::<String>()
          .trim_end()
          .to_string()
      })
      .collect()
  }

  #[test]
  fn expandable_bodies_hang_on_one_gutter() {
    use crate::chat::Detail;
    use crate::compaction_row::render_compaction_summary;
    let theme = crate::theme::Theme::builtin("forge", crate::theme::ColorMode::TrueColor);
    let gutter = Span::styled(
      crate::branch::BRANCH_GUTTER.to_string(),
      theme.fg_style(ThemeColor::Dim),
    );
    let body = "w".repeat(57);
    let head = format!(" {}{}", crate::branch::BRANCH_GUTTER, "w".repeat(56));
    let tail = format!("{}w", crate::branch::BRANCH_INDENT);
    let skill = SkillInvocationRow {
      name: "review".to_string(),
      content: body.clone(),
    };
    let goal = InjectedPromptRow {
      kind: InjectedPromptKind::Goal {
        kind: Some("continuation".to_string()),
        objective: Some("Ship.".to_string()),
      },
      body: Some(body.clone()),
    };
    let shell = ShellCompletionRow {
      pid: None,
      exit_code: Some(0),
      stopped_by: None,
      content: body.clone(),
    };
    let panel = CustomPanelRow {
      custom_type: "notice".to_string(),
      content: body.clone(),
    };
    let compacted = format!(" {body}");
    let cases = vec![
      (
        Some((
          skill_invocation::render_skill_invocation(&skill, Detail::Overview, &theme, 60, false),
          vec![" [skill] review"],
        )),
        skill_invocation::render_skill_invocation(&skill, Detail::All, &theme, 60, false),
        vec![" [skill] review"],
      ),
      (
        Some((
          injected_prompt::render_injected_prompt(&goal, Detail::Overview, &theme, 60, true),
          vec!["", " Goal continuation - Ship."],
        )),
        injected_prompt::render_injected_prompt(&goal, Detail::All, &theme, 60, true),
        vec!["", " Goal continuation - Ship."],
      ),
      (
        Some((
          render::render_shell_completion(&shell, Detail::Overview, &theme, 60, false),
          vec![" ok Background shell command finished"],
        )),
        render::render_shell_completion(&shell, Detail::All, &theme, 60, false),
        vec![" ok Background shell command finished"],
      ),
      (
        None,
        render::render_custom_panel(&panel, &theme, 60),
        vec!["", " [notice]"],
      ),
      (
        Some((
          render_compaction_summary(&body, 480, None, false, &theme, 60),
          vec![" * Context compacted", compacted.as_str()],
        )),
        render_compaction_summary(&body, 480, None, true, &theme, 60),
        vec![" * Context compacted - Compacted from 480 tokens"],
      ),
    ];
    for (collapsed, expanded, header) in cases {
      if let Some((rows, text)) = collapsed {
        assert_eq!(plain_rows(&rows), text, "{rows:?}");
      }
      let mut text = header.clone();
      text.extend([head.as_str(), tail.as_str()]);
      assert_eq!(plain_rows(&expanded), text, "{expanded:?}");
      assert_eq!(expanded[header.len()][1], gutter, "{expanded:?}");
    }
  }
}

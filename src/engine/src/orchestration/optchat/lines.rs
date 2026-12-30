use eukhe_chord::json::JsonValue;
use eukhe_durable::entries::{ASSISTANT_ENTRY, TOOL_RESULT_ENTRY};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::EntryRecord;
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::pi_ai::{
  AssistantContentBlock, ImageContent, Message, UserContent, UserContentBlock,
};

use crate::session::memory::{cap_text, labeled, text_pieces, Kind};
use crate::storage::entries::{
  input_origin, is_input_entry, user_contents, BASH_ENTRY, CUSTOM_ENTRY,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogLine {
  pub kind: Kind,
  pub text: String,
  pub images: Vec<ImageContent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lead {
  Joins,
  State,
}

pub(crate) fn lead_of(entry: &EntryRecord) -> Lead {
  if is_input_entry(entry) || entry.kind == BASH_ENTRY.kind() {
    return Lead::Joins;
  }
  if entry.kind == CUSTOM_ENTRY.kind() {
    return match classify_custom(entry) {
      CustomRow::Report(_) | CustomRow::Nudge => Lead::Joins,
      CustomRow::State => Lead::State,
    };
  }
  Lead::State
}

/// # Errors
pub(crate) fn entry_lines(entries: &[EntryRecord]) -> SessionResult<Vec<LogLine>> {
  let mut lines = Vec::new();
  for entry in entries {
    for (kind, text, blocks) in whole_lines(entry)? {
      let mut images = blocks_images(blocks);
      lines.extend(text_pieces(&text).map(|piece| LogLine {
        kind,
        text: piece.to_owned(),
        images: std::mem::take(&mut images),
      }));
    }
  }
  Ok(lines)
}

pub(super) fn entry_line_count(entry: &EntryRecord) -> SessionResult<usize> {
  Ok(
    whole_lines(entry)?
      .iter()
      .map(|(_, text, _)| text_pieces(text).count())
      .sum(),
  )
}

/// # Errors
pub(crate) fn chat_text(entries: &[EntryRecord]) -> SessionResult<String> {
  let mut lines = Vec::new();
  for entry in entries {
    lines.extend(
      whole_lines(entry)?
        .into_iter()
        .map(|(kind, text, _)| labeled(kind, &text)),
    );
  }
  Ok(lines.join("\n"))
}

type WholeLine<'a> = (Kind, String, &'a [UserContentBlock]);

fn whole_lines(entry: &EntryRecord) -> SessionResult<Vec<WholeLine<'_>>> {
  if is_input_entry(entry) {
    return input_lines(entry);
  }
  let messages = entry.model.as_deref().unwrap_or_default();
  if entry.kind == ASSISTANT_ENTRY.kind() {
    return Ok(messages.iter().flat_map(assistant_lines).collect());
  }
  if entry.kind == TOOL_RESULT_ENTRY.kind() {
    return Ok(messages.iter().filter_map(tool_result_line).collect());
  }
  if entry.kind == CUSTOM_ENTRY.kind() {
    let CustomRow::Report(custom_type) = classify_custom(entry) else {
      return Ok(Vec::new());
    };
    let text = user_contents(entry)
      .map(user_text)
      .collect::<Vec<_>>()
      .join("\n");
    if text.trim().is_empty() {
      return Ok(Vec::new());
    }
    return Ok(vec![(
      Kind::Work,
      custom_report_line(entry, custom_type, &text),
      &[],
    )]);
  }
  if entry.kind == BASH_ENTRY.kind() {
    return Ok(bash_line(entry).into_iter().collect());
  }
  Ok(Vec::new())
}

fn input_lines(entry: &EntryRecord) -> SessionResult<Vec<WholeLine<'_>>> {
  let origin = input_origin(entry)?;
  let words = user_contents(entry)
    .map(|content| (content, user_text(content)))
    .filter(|(_, text)| !text.trim().is_empty());
  match origin {
    InputOrigin::User | InputOrigin::Loop { iteration: 1 } => Ok(
      words
        .map(|(content, text)| (Kind::User, text, user_content_blocks(content)))
        .collect(),
    ),
    InputOrigin::Loop { .. }
    | InputOrigin::Goal { .. }
    | InputOrigin::Autonomous { .. }
    | InputOrigin::Director
    | InputOrigin::QuotaResume
    | InputOrigin::CompactionResume
    | InputOrigin::RestartResume => Ok(Vec::new()),
    InputOrigin::Report { report } => words
      .map(|(_, text)| -> SessionResult<WholeLine<'_>> {
        let body = report.body(&text).map_err(SessionError::other)?;
        Ok((Kind::Work, report_line(&report, body), &[]))
      })
      .collect(),
  }
}

fn flush_talk(entries: &mut Vec<WholeLine<'static>>, talk: &mut String) {
  if !talk.trim().is_empty() {
    entries.push((Kind::Eukhe, std::mem::take(talk), &[]));
  }
}

fn assistant_lines(message: &Message) -> Vec<WholeLine<'static>> {
  let Message::Assistant(assistant) = message else {
    return Vec::new();
  };
  let mut entries = Vec::new();
  let mut talk = String::new();
  for block in &assistant.content {
    match block {
      AssistantContentBlock::Text(text) => {
        if !talk.is_empty() && !text.text.is_empty() {
          talk.push('\n');
        }
        talk.push_str(&text.text);
      }
      AssistantContentBlock::ToolCall(call) => {
        flush_talk(&mut entries, &mut talk);
        let arguments = serde_json::Value::Object(call.arguments.clone());
        entries.push((Kind::Tool, format!("{} {arguments}", call.name), &[]));
      }
      AssistantContentBlock::Thinking(_) => {}
    }
  }
  flush_talk(&mut entries, &mut talk);
  entries
}

fn tool_result_line(message: &Message) -> Option<WholeLine<'_>> {
  let Message::ToolResult(result) = message else {
    return None;
  };
  Some((
    Kind::Echo,
    cap_text(&blocks_text(&result.content)),
    &result.content,
  ))
}

fn bash_line(entry: &EntryRecord) -> Option<WholeLine<'static>> {
  let data = entry.data.as_ref()?;
  if data.get("excludeFromContext").and_then(JsonValue::as_bool) == Some(true) {
    return None;
  }
  let field = |name: &str| data.get(name).and_then(JsonValue::as_str).unwrap_or("");
  let (command, output) = (field("command"), field("output"));
  Some((
    Kind::User,
    cap_text(&format!("Ran `{command}`\n{output}")),
    &[],
  ))
}

enum CustomRow<'a> {
  Report(&'a str),
  Nudge,
  State,
}

fn classify_custom(entry: &EntryRecord) -> CustomRow<'_> {
  let custom_type = entry
    .data
    .as_ref()
    .and_then(|data| data.get("customType"))
    .and_then(JsonValue::as_str)
    .unwrap_or_default();
  match custom_type {
    "goal_context" | "autonomous_status" => CustomRow::Nudge,
    crate::session::context::messages::HARNESS_DIGEST_CUSTOM_TYPE
    | "ipython_state"
    | "ipython_state_restored"
    | "python_skills_unavailable"
    | "thread_goal_state"
    | "refinement_notice"
    | "refinement_outcome"
    | "compaction_outcome"
    | "provider_retry_outcome"
    | "model_prompt_error"
    | crate::execution::rlm::kernel_unavailable_notice::KERNEL_UNAVAILABLE_CUSTOM_TYPE
    | "session_slash_command"
    | "session_slash_command_result"
    | "anthropic_subscription_warning_shown"
    | crate::orchestration::agent_messaging::AGENT_REPLY_OWED_CUSTOM_TYPE
    | crate::session::settings::SETTINGS_ERROR_CUSTOM_TYPE
    | eukhe_types::custom_type::OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE
    | eukhe_types::custom_type::SPAWN_FAILED_NOTICE_CUSTOM_TYPE => CustomRow::State,
    custom_type => CustomRow::Report(custom_type),
  }
}

fn report_line(report: &Report, body: &str) -> String {
  let (id, headline) = match report {
    Report::AgentMessage { from, name } => (from.sender_label(name), String::new()),
    Report::ChildExited { child, exit } => (
      format!("child:{child}"),
      format!("exited ({})", exit.label()),
    ),
    Report::ChildStopped { child, left, items } => (
      format!("child:{child}"),
      format!("stopped ({left} of {items} items left)"),
    ),
    Report::ChildFailed {
      child,
      failure: Some(failure),
    } => (format!("child:{child}"), format!("failed ({failure})")),
    Report::ChildFailed {
      child,
      failure: None,
    } => (format!("child:{child}"), "failed".to_owned()),
    Report::Heartbeat { schedule, run } => {
      ("heartbeat".to_owned(), format!("{schedule} run#{run}"))
    }
    Report::BashDone {
      pid,
      exit_code,
      stopped_by: None,
    } => (
      "bash".to_owned(),
      format!("done pid:{pid} exit:{exit_code}"),
    ),
    Report::BashDone {
      pid,
      exit_code,
      stopped_by: Some(stopper),
    } => (
      "bash".to_owned(),
      format!("stopped by {} pid:{pid} exit:{exit_code}", stopper.label()),
    ),
    Report::JobSettled { job, status } => (
      format!("job:{job}"),
      format!("settled ({})", status.label()),
    ),
  };
  let mut line = format!("[{id}] {headline}");
  if !body.is_empty() {
    if !headline.is_empty() {
      line.push('\n');
    }
    line.push_str(body);
  }
  line
}

fn custom_report_line(entry: &EntryRecord, custom_type: &str, text: &str) -> String {
  let reply = entry
    .data
    .as_ref()
    .filter(|_| custom_type == crate::orchestration::agent_messaging::AGENT_REPLY_CUSTOM_TYPE)
    .and_then(|data| data.get("details"))
    .and_then(|details| {
      Some((
        details.get("from")?.as_str()?,
        details.get("message")?.as_str()?,
      ))
    });
  if let Some((from, message)) = reply {
    format!(
      "[{}] {message}",
      crate::orchestration::agent_messaging::sanitize_message_header_value(from)
    )
  } else {
    format!("[{custom_type}] {text}")
  }
}

pub(crate) fn user_text(content: &UserContent) -> String {
  match content {
    UserContent::Text(text) => text.clone(),
    UserContent::Blocks(blocks) => blocks_text(blocks),
  }
}

pub(crate) fn user_images(content: &UserContent) -> Vec<ImageContent> {
  blocks_images(user_content_blocks(content))
}

fn user_content_blocks(content: &UserContent) -> &[UserContentBlock] {
  match content {
    UserContent::Text(_) => &[],
    UserContent::Blocks(blocks) => blocks,
  }
}

fn blocks_text(blocks: &[UserContentBlock]) -> String {
  blocks
    .iter()
    .map(|block| match block {
      UserContentBlock::Text(text) => text.text.to_string(),
      UserContentBlock::Image(image) => format!("[image: {}]", image.mime_type),
    })
    .collect::<Vec<_>>()
    .join("\n")
}

fn blocks_images(blocks: &[UserContentBlock]) -> Vec<ImageContent> {
  blocks
    .iter()
    .filter_map(|block| match block {
      UserContentBlock::Image(image) => Some(image.clone()),
      UserContentBlock::Text(_) => None,
    })
    .collect()
}

use eukhe_chord::json::{JsonError, JsonValue};
use eukhe_durable::entries::{Entry, UserData, USER_ENTRY};
use eukhe_durable::harness::types::InputEntry;
use eukhe_durable::types::{EntryData, EntryDraft, EntryRecord, TypedEntryDraft};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{Message, TextContent, UserContent, UserContentBlock, UserMessage};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::durable::messages::{
  bash_execution_to_text, COMPACTION_OUTCOME_CUSTOM_TYPE, PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE,
  REFINEMENT_OUTCOME_CUSTOM_TYPE, SESSION_SLASH_COMMAND_CUSTOM_TYPE,
  SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
};

pub static CUSTOM_ENTRY: Entry<CustomEntryData> = define("eukhe.custom");

pub static BASH_ENTRY: Entry<BashEntryData> = define("eukhe.bash");

pub static BRANCH_SUMMARY_ENTRY: Entry<BranchSummaryData> = define("eukhe.branch-summary");

pub static COMPACTION_SUMMARY_ENTRY: Entry<eukhe_types::session::CompactionSummaryMessage> =
  define("eukhe.compaction-summary");

pub static CUSTOM_STATE_ENTRY: Entry<CustomStateData> = define("eukhe.custom-state");

const fn define<D>(kind: &'static str) -> Entry<D> {
  match Entry::define(kind) {
    Ok(entry) => entry,
    Err(_) => panic!("eukhe entry kinds are non-empty"),
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomEntryData {
  pub custom_type: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub content: Option<UserContent>,
  pub display: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<Value>,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub input: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub origin: Option<InputOrigin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BashEntryData {
  pub command: String,
  pub output: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub exit_code: Option<i64>,
  pub cancelled: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub omitted: Option<eukhe_types::output::OmittedOutput>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub artifact: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub exclude_from_context: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummaryData {
  pub summary: String,
  pub from_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<Value>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub from_hook: Option<bool>,
  pub timestamp: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomStateData {
  pub custom_type: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub data: Option<Value>,
}

#[must_use]
pub fn is_display_only_custom_type(custom_type: &str) -> bool {
  matches!(
    custom_type,
    SESSION_SLASH_COMMAND_CUSTOM_TYPE
      | SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE
      | COMPACTION_OUTCOME_CUSTOM_TYPE
      | REFINEMENT_OUTCOME_CUSTOM_TYPE
      | PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE
      | crate::durable::messages::HARNESS_DIGEST_CUSTOM_TYPE
      | crate::prompts::model_prompts::MODEL_PROMPT_ERROR_CUSTOM_TYPE
      | crate::agent_messaging::AGENT_REPLY_OWED_CUSTOM_TYPE
      | crate::durable::tool_surface::TOOL_ISSUE_CUSTOM_TYPE
      | crate::durable::directors::DIRECTOR_NOTICE_CUSTOM_TYPE
      | crate::durable::loop_mode::LOOP_NOTICE_CUSTOM_TYPE
      | crate::durable::budget::BUDGET_NOTICE_CUSTOM_TYPE
      | crate::durable::acceptance::ACCEPTANCE_CUSTOM_TYPE
      | crate::durable::settings::SETTINGS_ERROR_CUSTOM_TYPE
      | crate::durable::compaction::auxiliary_model::AUXILIARY_MODEL_NOTICE_CUSTOM_TYPE
      | crate::durable::models::DEFAULT_MODEL_NOTICE_CUSTOM_TYPE
      | crate::durable::models::MODEL_BACKUP_SWITCH_CUSTOM_TYPE
      | crate::durable::rlm::kernel_unavailable_notice::KERNEL_UNAVAILABLE_CUSTOM_TYPE
      | eukhe_types::custom_type::WORKER_RESTART_NOTICE_CUSTOM_TYPE
      | eukhe_types::custom_type::OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE
      | eukhe_types::custom_type::SPAWN_FAILED_NOTICE_CUSTOM_TYPE
  )
}

/// # Errors
pub fn custom_entry_draft(
  custom_type: impl Into<String>,
  content: UserContent,
  display: bool,
  details: Option<Value>,
  timestamp: u64,
) -> Result<EntryDraft, JsonError> {
  let custom_type = custom_type.into();
  let (model, content) = if is_display_only_custom_type(&custom_type) {
    (None, Some(content))
  } else {
    let content = match content {
      UserContent::Text(text) => {
        UserContent::Blocks(vec![UserContentBlock::Text(TextContent::new(text))])
      }
      blocks @ UserContent::Blocks(_) => blocks,
    };
    (Some(vec![user_message(content, timestamp)]), None)
  };
  CUSTOM_ENTRY.draft(&TypedEntryDraft {
    model,
    data: CustomEntryData {
      custom_type,
      content,
      display,
      details,
      input: false,
      origin: None,
    },
    head: None,
    edits: None,
  })
}

/// # Errors
pub fn input_entry(
  custom_type: impl Into<String>,
  content: UserContent,
  display: bool,
  details: Option<Value>,
  origin: InputOrigin,
) -> Result<InputEntry, JsonError> {
  let data = CustomEntryData {
    custom_type: custom_type.into(),
    content: Some(content),
    display,
    details,
    input: true,
    origin: Some(origin),
  };
  Ok(InputEntry {
    kind: CUSTOM_ENTRY.kind().to_owned(),
    data: EntryData::encode(&data)?,
  })
}

pub(crate) fn input_origin(entry: &EntryRecord) -> Result<InputOrigin, JsonError> {
  if entry.kind == USER_ENTRY.kind() {
    return Ok(UserData::decode(entry.data.as_ref())?.origin);
  }
  let data = CustomEntryData::decode(entry.data.as_ref())?;
  Ok(data.origin.unwrap_or(InputOrigin::User))
}

#[must_use]
pub fn is_input_entry(entry: &EntryRecord) -> bool {
  if entry.kind == USER_ENTRY.kind() {
    return true;
  }
  entry.kind == CUSTOM_ENTRY.kind()
    && entry.model.is_some()
    && entry
      .data
      .as_ref()
      .and_then(|data| data.get("input"))
      .and_then(JsonValue::as_bool)
      == Some(true)
}

pub(super) fn user_contents(entry: &EntryRecord) -> impl Iterator<Item = &UserContent> {
  entry
    .model
    .iter()
    .flatten()
    .filter_map(|message| match message {
      Message::User(user) => Some(&user.content),
      Message::Assistant(_) | Message::ToolResult(_) | Message::System(_) => None,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct HiddenInput<'a> {
  pub custom_type: &'static str,
  pub origin: InputOrigin,
  pub message: &'a UserMessage,
}

impl HiddenInput<'_> {
  #[must_use]
  pub fn details(&self) -> Value {
    serde_json::json!({ "origin": self.origin })
  }
}

#[must_use]
pub fn hidden_input(entry: &EntryRecord) -> Option<HiddenInput<'_>> {
  if entry.kind != USER_ENTRY.kind() {
    return None;
  }
  let origin = UserData::decode(entry.data.as_ref()).ok()?.origin;
  let custom_type = origin.hidden_custom_type()?;
  let Some(Message::User(message)) = entry.model.as_deref().and_then(<[Message]>::first) else {
    return None;
  };
  Some(HiddenInput {
    custom_type,
    origin,
    message,
  })
}

#[must_use]
pub fn custom_entry_content<'a>(
  model: Option<&'a [Message]>,
  data: &'a CustomEntryData,
) -> Option<&'a UserContent> {
  if let Some(content) = &data.content {
    return Some(content);
  }
  match model.and_then(<[Message]>::first) {
    Some(Message::User(message)) => Some(&message.content),
    Some(Message::System(_) | Message::Assistant(_) | Message::ToolResult(_)) | None => None,
  }
}

#[must_use]
pub fn bash_entry_text(data: &BashEntryData) -> String {
  bash_execution_to_text(&eukhe_types::session::BashExecutionMessage {
    command: data.command.clone(),
    output: data.output.clone(),
    exit_code: data.exit_code,
    cancelled: data.cancelled,
    omitted: data.omitted,
    artifact: data.artifact.clone(),
    timestamp: 0,
    exclude_from_context: data.exclude_from_context,
  })
}

/// # Errors
pub fn bash_entry_draft(data: BashEntryData, timestamp: u64) -> Result<EntryDraft, JsonError> {
  let model = (!data.exclude_from_context.unwrap_or(false)).then(|| {
    vec![user_message(
      UserContent::Blocks(vec![UserContentBlock::Text(TextContent::new(
        bash_entry_text(&data),
      ))]),
      timestamp,
    )]
  });
  BASH_ENTRY.draft(&TypedEntryDraft {
    model,
    data,
    head: None,
    edits: None,
  })
}

fn user_message(content: UserContent, timestamp: u64) -> Message {
  Message::User(UserMessage { content, timestamp })
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  fn text(message: &Message) -> &str {
    match message {
      Message::User(UserMessage {
        content: UserContent::Blocks(blocks),
        ..
      }) => match blocks.as_slice() {
        [UserContentBlock::Text(text)] => &text.text,
        other => panic!("one text block expected: {other:?}"),
      },
      other => panic!("user blocks expected: {other:?}"),
    }
  }

  #[test]
  fn custom_entries_reach_the_model_unless_display_only() {
    let draft = custom_entry_draft(
      "agent_message",
      UserContent::Text("[agent-message from x] hi".to_owned()),
      true,
      Some(json!({"from": "x"})),
      7,
    )
    .expect("draft");
    assert_eq!(draft.kind, "eukhe.custom");
    let model = draft.model.expect("model");
    assert_eq!(text(&model[0]), "[agent-message from x] hi");
    assert_eq!(
      serde_json::to_value(draft.data.expect("data")).expect("json"),
      json!({"customType": "agent_message", "display": true, "details": {"from": "x"}})
    );

    let shown = custom_entry_draft(
      COMPACTION_OUTCOME_CUSTOM_TYPE,
      UserContent::Text("compacted".to_owned()),
      true,
      None,
      7,
    )
    .expect("draft");
    assert_eq!(shown.model, None);
    assert_eq!(
      serde_json::to_value(shown.data.expect("data")).expect("json"),
      json!({"customType": COMPACTION_OUTCOME_CUSTOM_TYPE, "content": "compacted", "display": true})
    );
  }

  #[test]
  fn bash_entries_render_the_old_llm_text() {
    let data = BashEntryData {
      command: "cargo test".to_owned(),
      output: "ok".to_owned(),
      exit_code: Some(1),
      cancelled: false,
      omitted: None,
      artifact: None,
      exclude_from_context: None,
    };
    let draft = bash_entry_draft(data.clone(), 3).expect("draft");
    assert_eq!(draft.kind, "eukhe.bash");
    assert_eq!(
      text(&draft.model.expect("model")[0]),
      "Ran `cargo test`\n```\nok\n```\n\nCommand exited with code 1"
    );
    assert_eq!(
      serde_json::to_value(draft.data.expect("data")).expect("json"),
      json!({"command": "cargo test", "output": "ok", "exitCode": 1, "cancelled": false})
    );
    let excluded = bash_entry_draft(
      BashEntryData {
        exclude_from_context: Some(true),
        ..data
      },
      3,
    )
    .expect("draft");
    assert_eq!(excluded.model, None);
  }
}

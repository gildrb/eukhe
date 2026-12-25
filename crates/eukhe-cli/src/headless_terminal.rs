use eukhe_ai::utils::text::MessageContent;
use std::collections::HashSet;

use eukhe_ai::utils::retry::is_budget_refusal;
use eukhe_bend::rules::headless::Primary;
use eukhe_chord::context::Context;
use eukhe_core::durable::budget::{BUDGET_NOTICE_CUSTOM_TYPE, BUDGET_STATUS_CUSTOM_TYPE};
use eukhe_core::durable::messages::{
  COMPACTION_OUTCOME_CUSTOM_TYPE, HARNESS_DIGEST_CUSTOM_TYPE, PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE,
  REFINEMENT_NOTICE_CUSTOM_TYPE, REFINEMENT_OUTCOME_CUSTOM_TYPE,
  SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
};
use eukhe_core::durable::{custom_entry_content, CUSTOM_ENTRY};
use eukhe_durable::entries::ASSISTANT_ENTRY;
use eukhe_durable::harness::{Conversation, ConversationEntryQuery};
use eukhe_durable::types::{ContextEditAction, EntryId, EntryRecord};
use eukhe_types::custom_type::OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE;
use eukhe_types::pi_ai::{AssistantContentBlock, AssistantMessage, Message, StopReason};

const PAGE: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HeadlessPrimary {
  Answer(Vec<AssistantContentBlock>),
  Unfinished(Vec<AssistantContentBlock>),
  BudgetRefused(String),
  ProviderError(String),
  Aborted(String),
  SlashOk(String),
  SlashFailed(String),
}

impl From<AssistantMessage> for HeadlessPrimary {
  fn from(message: AssistantMessage) -> Self {
    let failure = match message.stop_reason {
      StopReason::Stop | StopReason::Length => return Self::Answer(message.content),
      StopReason::ToolUse | StopReason::Pending | StopReason::Deferred => {
        return Self::Unfinished(message.content);
      }
      StopReason::Error if is_budget_refusal(&message) => Self::BudgetRefused,
      StopReason::Error => Self::ProviderError,
      StopReason::Aborted => Self::Aborted,
    };
    failure(
      message
        .error_message
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| format!("Request {}", message.stop_reason)),
    )
  }
}

impl HeadlessPrimary {
  pub(crate) fn kind(&self) -> Primary {
    match self {
      Self::Answer(_) => Primary::Answer,
      Self::Unfinished(_) => Primary::Unfinished,
      Self::BudgetRefused(_) => Primary::BudgetRefused,
      Self::ProviderError(_) => Primary::ProviderError,
      Self::Aborted(_) => Primary::Aborted,
      Self::SlashOk(_) => Primary::SlashOk,
      Self::SlashFailed(_) => Primary::SlashFailed,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompactionOutcome {
  pub content: String,
  pub outcome: CompactionResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompactionResult {
  Failed,
  Other,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HeadlessTerminalResult {
  pub primary: Option<HeadlessPrimary>,
  pub compaction_outcomes: Vec<CompactionOutcome>,
  pub warnings: Vec<String>,
}

enum Step {
  Outcome(CompactionOutcome),
  Warning(String),
  Skip,
  Stop(Option<HeadlessPrimary>),
}

/// # Errors
pub(crate) async fn select_terminal_result(
  conversation: &Conversation,
  cx: &Context,
) -> Result<HeadlessTerminalResult, eukhe_durable::session::SessionError> {
  let mut walk = Walk::default();
  let mut pages = conversation.entry_pages(ConversationEntryQuery::default(), PAGE, cx);
  while let Some(entries) = pages.next_page().await? {
    if entries.into_iter().any(|entry| walk.take(entry)) {
      return Ok(walk.result);
    }
  }
  Ok(walk.result)
}

#[derive(Default)]
struct Walk {
  result: HeadlessTerminalResult,
  omitted: HashSet<EntryId>,
}

impl Walk {
  fn take(&mut self, entry: EntryRecord) -> bool {
    self.omitted.extend(
      entry
        .edits
        .iter()
        .flatten()
        .filter(|edit| matches!(edit.action, ContextEditAction::Omit))
        .map(|edit| edit.target),
    );
    match step(entry, &self.omitted) {
      Step::Outcome(outcome) => self.result.compaction_outcomes.insert(0, outcome),
      Step::Warning(warning) => self.result.warnings.insert(0, warning),
      Step::Skip => {}
      Step::Stop(primary) => {
        self.result.primary = primary;
        return true;
      }
    }
    false
  }
}

fn step(entry: EntryRecord, omitted: &HashSet<EntryId>) -> Step {
  if ASSISTANT_ENTRY.is(Some(&entry)) {
    if omitted.contains(&entry.id) {
      return Step::Skip;
    }
    let assistant = entry
      .model
      .and_then(|messages| messages.into_iter().next())
      .and_then(|message| {
        if let Message::Assistant(message) = message {
          Some(message.into())
        } else {
          None
        }
      });
    return Step::Stop(assistant);
  }
  let has_model = entry.model.is_some();
  let custom = match CUSTOM_ENTRY.narrow(entry) {
    Ok(Some(custom)) => custom,
    Ok(None) if has_model => return Step::Stop(None),
    Ok(None) | Err(_) => return Step::Skip,
  };
  let data = custom.data();
  let content = || {
    custom_entry_content(custom.entry().model.as_deref(), data)
      .map_or_default(|content| content.content_text("").into_owned())
  };
  let detail = |key: &str| data.details.as_ref().and_then(|details| details.get(key));
  let succeeded = || detail("success").and_then(serde_json::Value::as_bool) == Some(true);
  match data.custom_type.as_str() {
    COMPACTION_OUTCOME_CUSTOM_TYPE => Step::Outcome(CompactionOutcome {
      content: content(),
      outcome: if detail("outcome").and_then(serde_json::Value::as_str) == Some("failed") {
        CompactionResult::Failed
      } else {
        CompactionResult::Other
      },
    }),
    OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE => Step::Warning(content()),
    REFINEMENT_OUTCOME_CUSTOM_TYPE
    | REFINEMENT_NOTICE_CUSTOM_TYPE
    | HARNESS_DIGEST_CUSTOM_TYPE
    | BUDGET_STATUS_CUSTOM_TYPE
    | BUDGET_NOTICE_CUSTOM_TYPE => Step::Skip,
    PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE if succeeded() => Step::Skip,
    SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE => Step::Stop(Some(
      if succeeded() && detail("severity").and_then(serde_json::Value::as_str) != Some("error") {
        HeadlessPrimary::SlashOk(content())
      } else {
        HeadlessPrimary::SlashFailed(content())
      },
    )),
    _ => Step::Stop(None),
  }
}

#[cfg(test)]
#[path = "headless_terminal_tests.rs"]
mod tests;

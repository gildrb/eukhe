use eukhe_ai::utils::text::MessageContent;
use eukhe_chord::json::JsonError;
use eukhe_durable::entries::{CompactionSummary, COMPACTION_ENTRY};
use eukhe_durable::types::EntryRecord;
use eukhe_types::pi_ai::{ContentBlockText, Message, UserContent};
use eukhe_types::session::AgentMessage;

use super::utils::format_file_operations;
use crate::durable::messages::{COMPACTION_SUMMARY_PREFIX, COMPACTION_SUMMARY_SUFFIX};

#[must_use]
pub fn summary_body(summary: &CompactionSummary) -> String {
  format!(
    "{}{}",
    summary.summary,
    format_file_operations(&summary.read_files, &summary.modified_files)
  )
}

#[must_use]
pub fn rendered_summary(summary: &CompactionSummary) -> String {
  format!(
    "{COMPACTION_SUMMARY_PREFIX}{}{COMPACTION_SUMMARY_SUFFIX}",
    summary_body(summary)
  )
}

/// # Errors
pub fn compaction_summary_text(entry: &EntryRecord) -> Result<String, JsonError> {
  let Some(compaction) = COMPACTION_ENTRY.narrow(entry.clone())? else {
    return Ok(String::new());
  };
  Ok(match &compaction.data().summary {
    Some(summary) => summary_body(summary),
    None => user_text(entry.model.as_deref().unwrap_or_default())
      .unwrap_or_default()
      .to_owned(),
  })
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct PreviousSummary {
  pub(crate) summary: Option<String>,
  pub(crate) read_files: Vec<String>,
  pub(crate) modified_files: Vec<String>,
}

/// # Errors
pub(crate) fn previous_summary(head: &EntryRecord) -> Result<PreviousSummary, JsonError> {
  let Some(compaction) = COMPACTION_ENTRY.narrow(head.clone())? else {
    return Ok(PreviousSummary::default());
  };
  Ok(match &compaction.data().summary {
    Some(summary) => PreviousSummary {
      summary: (!summary.summary.trim().is_empty()).then(|| summary.summary.clone()),
      read_files: summary.read_files.clone(),
      modified_files: summary.modified_files.clone(),
    },
    None => PreviousSummary {
      summary: user_text(head.model.as_deref().unwrap_or_default()).map(str::to_owned),
      read_files: Vec::new(),
      modified_files: Vec::new(),
    },
  })
}

const RECENT_STATE_ANCHOR_MAX_CHARS: usize = 2_000;

#[must_use]
pub fn recent_state_anchor<'a>(
  messages: impl DoubleEndedIterator<Item = &'a Message>,
) -> Option<String> {
  for assistant in messages.rev().filter_map(Message::as_assistant) {
    let content = assistant.content.content_text("\n");
    let text = content.trim();
    if text.is_empty() {
      continue;
    }
    let chars = text.chars().count();
    return Some(if chars > RECENT_STATE_ANCHOR_MAX_CHARS {
      text
        .chars()
        .skip(chars - RECENT_STATE_ANCHOR_MAX_CHARS)
        .collect()
    } else {
      text.to_owned()
    });
  }
  None
}

#[must_use]
pub fn user_text(messages: &[Message]) -> Option<&str> {
  let [Message::User(user), ..] = messages else {
    return None;
  };
  match &user.content {
    UserContent::Text(text) => Some(text),
    UserContent::Blocks(blocks) => blocks.iter().find_map(ContentBlockText::text_block),
  }
}

pub fn flattened_models<'a>(
  entries: impl DoubleEndedIterator<Item = &'a EntryRecord>,
) -> impl DoubleEndedIterator<Item = &'a Message> {
  entries.filter_map(|entry| entry.model.as_deref()).flatten()
}

pub fn agent_messages<'a>(
  messages: impl Iterator<Item = &'a Message>,
) -> anyhow::Result<Vec<AgentMessage>> {
  messages
    .filter(|message| !matches!(message, Message::System(_)))
    .map(|message| Ok(serde_json::from_value(serde_json::to_value(message)?)?))
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rendered_summary_wraps_the_text_and_the_file_lists() {
    let summary = CompactionSummary {
      summary: "The story so far.".to_owned(),
      read_files: vec!["/a.rs".to_owned()],
      modified_files: Vec::new(),
    };
    assert_eq!(
            rendered_summary(&summary),
            format!(
                "{COMPACTION_SUMMARY_PREFIX}The story so far.\n\n<read-files>\n/a.rs\n</read-files>{COMPACTION_SUMMARY_SUFFIX}"
            )
        );
  }
}

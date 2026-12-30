use super::{AssistantMessage, ChatEntry, TurnOutcome};
use crate::render::glyphs::{SEP, WARN};
use crate::status::turn_usage::TurnUsage;
use crate::transcript::chat::StatusKind;

pub(crate) fn failure_row(error: &str) -> ChatEntry {
  ChatEntry::Assistant(Box::new(AssistantMessage {
    blocks: Vec::new(),
    has_tool_calls: false,
    streaming: false,
    error: Some(format!("Error: {error}")),
    aborted: false,
  }))
}

pub(crate) fn no_reply_row() -> ChatEntry {
  let report = crate::transcript::error_summary::failure_report("", None).unwrap_or_default();
  ChatEntry::Status {
    text: format!("{WARN} The turn ended without a reply{SEP}{report}"),
    kind: StatusKind::Warning,
  }
}

pub(crate) fn aborted_row(text: String) -> ChatEntry {
  ChatEntry::Assistant(Box::new(AssistantMessage {
    blocks: Vec::new(),
    has_tool_calls: false,
    streaming: false,
    error: Some(text),
    aborted: true,
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnTail<'a> {
  Running,
  Ended(Option<&'a str>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TurnBoundary<'a> {
  NextPrompt,
  RunEnded(Option<&'a str>),
}

#[derive(Debug, Default)]
pub(super) struct TurnFold {
  last: Option<TurnOutcome>,
  needs_failure_row: bool,
  usage: TurnUsage,
}

impl TurnFold {
  pub(super) fn carrying(usage: TurnUsage) -> Self {
    Self {
      usage,
      ..Self::default()
    }
  }

  pub(super) fn assistant(&mut self, message: &eukhe_types::ai::AssistantMessage, counted: bool) {
    let outcome = super::decoder::message_outcome(message, /*error*/ None);
    self.needs_failure_row = matches!(outcome, TurnOutcome::Failed(_))
      && message
        .content
        .iter()
        .any(|block| matches!(block, eukhe_types::ai::AssistantContentBlock::ToolCall(_)));
    self.last = Some(outcome);
    if counted {
      self.usage.add_message(message);
    }
  }

  pub(super) fn tool_failed(&mut self) {
    self.usage.tool_failed();
  }

  pub(super) fn outcome(&mut self) {
    self.needs_failure_row = false;
  }

  pub(super) fn usage(&self) -> TurnUsage {
    self.usage
  }

  pub(super) fn end(self, boundary: TurnBoundary<'_>) -> (Vec<ChatEntry>, TurnUsage) {
    let row = match self.last {
      None | Some(TurnOutcome::Continues) => match boundary {
        TurnBoundary::RunEnded(Some(error)) => Some(failure_row(error)),
        TurnBoundary::RunEnded(None) => Some(no_reply_row()),
        TurnBoundary::NextPrompt => return (Vec::new(), self.usage),
      },
      Some(TurnOutcome::Empty | TurnOutcome::Unreported) => Some(no_reply_row()),
      Some(TurnOutcome::Failed(error)) if self.needs_failure_row => Some(failure_row(&error)),
      Some(TurnOutcome::Failed(_) | TurnOutcome::Answered | TurnOutcome::Aborted) => None,
    };
    let footer = turn_footer(self.usage);
    (
      row.into_iter().chain(footer).collect(),
      TurnUsage::default(),
    )
  }
}

pub(crate) fn turn_footer(usage: TurnUsage) -> Option<ChatEntry> {
  (!usage.is_empty()).then(|| ChatEntry::TurnFooter(Box::new(usage)))
}

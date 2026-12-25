use std::time::Instant;

use eukhe_types::ai::AssistantContentBlock;
use eukhe_types::daemon::SessionEvent;
use eukhe_types::session::AgentMessage;

use crate::chat::{ChatEntry, Detail};
use crate::custom_message::injected_prompt::render_injected_prompt;
use crate::snapshot::{event_to_update, TurnUpdate};
use crate::theme::{ColorMode, Theme};
use crate::tool_card::{marks_failed, render_tool_card, ToolCallCard, ToolResultView};
use crate::turn_usage::{render_turn_footer, TurnUsage};
use crate::Line;

/// The width a trace takes when the terminal reports none.
const FALLBACK_WIDTH: usize = 100;

/// One print run's progress: the tool calls still running and the
/// current turn's usage.
pub struct PrintTrace {
  theme: Theme,
  width: usize,
  running: Vec<ToolCallCard>,
  usage: TurnUsage,
}

impl PrintTrace {
  /// A trace whose rows fit the controlling terminal's width.
  #[must_use]
  pub fn for_terminal() -> Self {
    let width = crossterm::terminal::size()
      .map_or(FALLBACK_WIDTH, |(columns, _)| usize::from(columns).max(1));
    Self::new(width)
  }

  /// A trace whose rows fit `width` columns.
  #[must_use]
  pub fn new(width: usize) -> Self {
    Self {
      theme: Theme::builtin(eukhe_theme::DEFAULT_THEME_NAME, ColorMode::TrueColor),
      width,
      running: Vec::new(),
      usage: TurnUsage::default(),
    }
  }

  /// The footer of the turn so far, when it reported usage, then one
  /// blank row before what follows (the answer, the next turn); the
  /// next turn sums from zero.
  pub fn finish(&mut self) -> Vec<String> {
    let usage = std::mem::take(&mut self.usage);
    if usage.is_empty() {
      return Vec::new();
    }
    let mut lines = plain_rows(&render_turn_footer(&usage, &self.theme, self.width));
    lines.push(String::new());
    lines
  }

  /// The lines one session event settles: a thinking summary per
  /// thinking block when its message settles, a tool call's summary row
  /// when it ends, an injected prompt's row when it arrives, the
  /// turn's footer when its run ends. Streamed updates settle nothing
  /// and are not decoded.
  pub fn push(&mut self, event: &SessionEvent) -> Vec<String> {
    match event {
      SessionEvent::MessageEnd {
        message: AgentMessage::Assistant(message),
      } => {
        self.usage.add_message(message);
        message
          .content
          .iter()
          .filter_map(|block| match block {
            AssistantContentBlock::Thinking(block) if !block.thinking.trim().is_empty() => {
              Some(crate::rows::thinking_summary(&block.thinking, self.width))
            }
            _ => None,
          })
          .collect()
      }
      SessionEvent::AgentEnd { .. } => self.finish(),
      SessionEvent::ToolExecutionStart {
        tool_call_id,
        tool_name,
        args,
      } => {
        self.running.push(ToolCallCard {
          id: tool_call_id.clone(),
          name: crate::tool_card::ToolName::from(tool_name.as_str()),
          args: args.clone(),
          started: true,
          started_at: Some(Instant::now()),
          ..ToolCallCard::default()
        });
        Vec::new()
      }
      SessionEvent::ToolExecutionEnd {
        tool_call_id,
        result,
        is_error,
        ..
      } => {
        let Some(index) = self
          .running
          .iter()
          .position(|card| card.id == *tool_call_id)
        else {
          if *is_error {
            self.usage.tool_failed();
          }
          return Vec::new();
        };
        let mut card = self.running.swap_remove(index);
        card.ended_at = Some(Instant::now());
        card.result = Some(ToolResultView::new(card.name.as_str(), result, *is_error));
        // The footer counts the calls their cards mark failed.
        if marks_failed(&card) {
          self.usage.tool_failed();
        }
        let rows = render_tool_card(&card, 0, Detail::Overview, &self.theme, self.width, false);
        plain_rows(&rows).into_iter().take(1).collect()
      }
      SessionEvent::MessageStart {
        message: AgentMessage::Custom(_),
        ..
      } => match event_to_update(event.clone()) {
        // A trace line has no blank lead row: plain_rows drops it.
        TurnUpdate::CustomRow(ChatEntry::InjectedPrompt(row)) => plain_rows(
          &render_injected_prompt(&row, Detail::Overview, &self.theme, self.width, false),
        ),
        _ => Vec::new(),
      },
      _ => Vec::new(),
    }
  }
}

/// The non-blank rows' text, trailing padding cut.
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
    .filter(|row| !row.is_empty())
    .collect()
}

#[cfg(test)]
#[path = "print_trace_tests.rs"]
mod tests;

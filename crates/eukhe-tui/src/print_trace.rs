use std::time::Instant;

use eukhe_types::ai::AssistantContentBlock;
use eukhe_types::daemon::SessionEvent;
use eukhe_types::session::AgentMessage;

use crate::chat::{ChatEntry, Detail};
use crate::custom_message::injected_prompt::render_injected_prompt;
use crate::snapshot::{event_to_update, TurnUpdate};
use crate::theme::{ColorMode, Theme};
use crate::tool_card::{marks_failed, render_tool_card, ToolCallCard, ToolResultView, ToolRun};
use crate::turn_usage::{render_turn_footer, TurnUsage};
use crate::Line;

const FALLBACK_WIDTH: usize = 100;

pub struct PrintTrace {
  theme: Theme,
  width: usize,
  running: Vec<ToolCallCard>,
  usage: TurnUsage,
}

impl PrintTrace {
  #[must_use]
  pub fn for_terminal() -> Self {
    let width = crossterm::terminal::size()
      .map_or(FALLBACK_WIDTH, |(columns, _)| usize::from(columns).max(1));
    Self::new(width)
  }

  #[must_use]
  pub fn new(width: usize) -> Self {
    Self {
      theme: Theme::builtin(eukhe_theme::DEFAULT_THEME_NAME, ColorMode::TrueColor),
      width,
      running: Vec::new(),
      usage: TurnUsage::default(),
    }
  }

  pub fn finish(&mut self) -> Vec<String> {
    let usage = std::mem::take(&mut self.usage);
    if usage.is_empty() {
      return Vec::new();
    }
    let mut lines = plain_rows(&render_turn_footer(&usage, &self.theme, self.width));
    lines.push(String::new());
    lines
  }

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
          run: ToolRun::Running {
            started_at: Some(Instant::now()),
          },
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
        let card = self.running.swap_remove(index);
        let view = ToolResultView::new(card.name.as_str(), result, *is_error);
        let card = card.apply_result(view, false, Instant::now());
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
        TurnUpdate::CustomRow(ChatEntry::InjectedPrompt(row)) => plain_rows(
          &render_injected_prompt(&row, Detail::Overview, &self.theme, self.width, false),
        ),
        _ => Vec::new(),
      },
      _ => Vec::new(),
    }
  }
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
    .filter(|row| !row.is_empty())
    .collect()
}

#[cfg(test)]
#[path = "print_trace_tests.rs"]
mod tests;

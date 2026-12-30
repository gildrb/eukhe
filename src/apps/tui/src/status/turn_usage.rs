use std::time::Duration;

use eukhe_types::ai::{AssistantContentBlock, AssistantMessage, StopReason};

use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::glyphs::{ELLIPSIS, MARK_FOOTER, SEP};
use crate::render::rows::Gutter;
use crate::{Line, Span};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TurnUsage {
  input: u64,
  output: u64,
  cache_read: u64,
  cache_write: u64,
  cost: f64,
  tools: u32,
  failed: u32,
  started_ms: u64,
  ended_ms: u64,
  continues: bool,
}

impl TurnUsage {
  pub fn add_message(&mut self, message: &AssistantMessage) {
    let usage = &message.usage;
    self.input = self.input.saturating_add(usage.input);
    self.output = self.output.saturating_add(usage.output);
    self.cache_read = self.cache_read.saturating_add(usage.cache_read);
    self.cache_write = self.cache_write.saturating_add(usage.cache_write);
    self.cost += usage.cost.total.as_f64();
    let calls = message
      .content
      .iter()
      .filter(|block| matches!(block, AssistantContentBlock::ToolCall(_)))
      .count();
    self.tools = self
      .tools
      .saturating_add(u32::try_from(calls).unwrap_or(u32::MAX));
    self.continues = message.stop_reason == StopReason::ToolUse;
    let streamed = message
      .timing
      .and_then(|timing| timing.last_token_ms.or(timing.first_token_ms))
      .unwrap_or(0);
    if message.timestamp > 0 {
      self.started_ms = match self.started_ms {
        0 => message.timestamp,
        started => started.min(message.timestamp),
      };
      self.ended_ms = self
        .ended_ms
        .max(message.timestamp.saturating_add(streamed));
    }
  }

  pub fn tool_failed(&mut self) {
    self.failed = self.failed.saturating_add(1);
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.input == 0 && self.output == 0 && self.cache_read == 0 && self.cache_write == 0
  }

  pub(crate) fn continues(&self) -> bool {
    self.continues
  }

  #[must_use]
  pub fn elapsed(&self) -> Option<Duration> {
    (self.ended_ms > self.started_ms)
      .then(|| Duration::from_millis(self.ended_ms - self.started_ms))
  }

  #[must_use]
  pub fn cache_hit_percent(&self) -> Option<u64> {
    if self.cache_read == 0 && self.cache_write == 0 {
      return None;
    }
    let prompt = self
      .input
      .saturating_add(self.cache_read)
      .saturating_add(self.cache_write);
    Some(u64::try_from(u128::from(self.cache_read) * 100 / u128::from(prompt)).unwrap_or(100))
  }

  #[must_use]
  pub fn row_text(&self) -> String {
    format!("{MARK_FOOTER} {}", self.figures())
  }

  fn figures(&self) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(5);
    if let Some(elapsed) = self.elapsed() {
      parts.push(format_elapsed(elapsed));
    }
    if self.tools > 0 {
      let noun =
        crate::transcript::memory_block::plural_word(u64::from(self.tools), "tool", "tools");
      parts.push(match self.failed {
        0 => format!("{} {noun}", self.tools),
        failed => format!("{} {noun}, {failed} failed", self.tools),
      });
    }
    parts.push(format!("in {}", format_tokens(self.input)));
    parts.push(format!("out {}", format_tokens(self.output)));
    if let Some(hit) = self.cache_hit_percent() {
      parts.push(format!(
        "cache r {} w {} ({hit}% hit)",
        format_tokens(self.cache_read),
        format_tokens(self.cache_write)
      ));
    }
    if self.cost > 0.0 {
      parts.push(format_cost(self.cost));
    }
    parts.join(SEP)
  }
}

#[must_use]
pub fn render_turn_footer(usage: &TurnUsage, theme: &Theme, width: usize) -> Vec<Line> {
  let dim = theme.fg_style(ThemeColor::Dim);
  let lead = Gutter::Step.mark_col() + crate::render::width::str_width(MARK_FOOTER) + 1;
  let figures = crate::render::width::truncate_to_width(
    &usage.figures(),
    width.saturating_sub(lead + 1),
    ELLIPSIS,
  );
  Gutter::Step.place(
    Some(Span::styled(MARK_FOOTER, dim)),
    vec![vec![Span::styled(figures, dim)]],
    theme,
    width,
  )
}

fn format_tokens(count: u64) -> String {
  let count_f = count as f64;
  match count {
    0..1_000 => count.to_string(),
    1_000..999_950 => format!("{:.1}k", count_f / 1e3),
    999_950..999_950_000 => format!("{:.1}M", count_f / 1e6),
    _ => format!("{:.1}B", count_f / 1e9),
  }
}

fn format_elapsed(elapsed: Duration) -> String {
  let seconds = elapsed.as_secs();
  if seconds < 60 {
    format!("{:.1}s", elapsed.as_secs_f64())
  } else if seconds < 3600 {
    format!("{}m{}s", seconds / 60, seconds % 60)
  } else {
    format!("{}h{}m", seconds / 3600, seconds % 3600 / 60)
  }
}

fn format_cost(cost: f64) -> String {
  if cost >= 0.01 {
    format!("${cost:.2}")
  } else if cost >= 0.001 {
    format!("${cost:.3}")
  } else {
    "<$0.001".to_string()
  }
}

#[cfg(test)]
mod tests;

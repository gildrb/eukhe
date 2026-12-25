use eukhe_types::daemon::ChatViewSnapshot;

use crate::branch::branch_block;
use crate::chat::Detail;
use crate::theme::{Theme, ThemeColor};
use crate::width::truncate_line;
use crate::{Line, Span};

#[must_use]
pub(crate) fn chat_view_summary(view: &ChatViewSnapshot) -> String {
  format!(
    "Chat view: {}, {}, {}",
    crate::memory_block::plural(view.lines, "line", "lines"),
    crate::memory_block::plural(view.messages, "message", "messages"),
    crate::memory_block::format_kb(view.bytes),
  )
}

pub(crate) fn render_chat_view(
  view: &ChatViewSnapshot,
  detail: Detail,
  theme: &Theme,
  width: usize,
  leading: bool,
) -> Vec<Line> {
  let mut out = Vec::new();
  if leading {
    out.push(Vec::new());
  }
  out.push(truncate_line(
    &vec![Span::styled(
      format!(" {} {}", crate::glyphs::NOTICE, chat_view_summary(view)),
      theme.fg_style(ThemeColor::Muted),
    )],
    width,
    "",
  ));
  if detail.tool_output_expanded() {
    out.extend(branch_block(
      &vec![Span::raw(view.text.clone())],
      theme,
      width,
    ));
  }
  out
}

#[cfg(test)]
#[path = "chat_view_block_tests.rs"]
mod tests;

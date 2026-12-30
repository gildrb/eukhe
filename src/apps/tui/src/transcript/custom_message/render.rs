use super::{
  AgentMessageDirection, AgentMessageRow, CustomPanelRow, ShellCompletionRow, AGENT_MESSAGE_LABEL,
};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::{pad_line, truncate_line, wrap_line, wrap_text};
use crate::transcript::chat::Detail;
use crate::{Line, Span};
use eukhe_types::job::BashStopper;

pub(crate) fn spacer() -> Line {
  Vec::new()
}

pub(super) fn card_rows(leading: bool) -> Vec<Line> {
  if leading {
    vec![spacer()]
  } else {
    Vec::new()
  }
}

pub(super) fn markdown_card(
  header: &Line,
  body: Option<&str>,
  detail: Detail,
  theme: &Theme,
  width: usize,
  leading: bool,
) -> Vec<Line> {
  let mut out = card_rows(leading);
  out.extend(text_rows(header, width));
  if let Some(body) = body.filter(|_| detail.tool_output_expanded()) {
    let mut md = crate::render::markdown::MarkdownStyle::from_theme(theme);
    md.body = theme.fg_style(ThemeColor::CustomMessageText);
    out.extend(crate::transcript::branch::branch_markdown(
      body, &md, theme, width,
    ));
  }
  out
}

pub(crate) fn custom_message_label(name: &str, theme: &Theme) -> Span {
  Span::styled(
    format!("[{name}]"),
    theme
      .fg_style(ThemeColor::CustomMessageLabel)
      .add_modifier(crate::render::style::Modifier::BOLD),
  )
}

pub(crate) fn text_rows(spans: &Line, width: usize) -> Vec<Line> {
  let content_width = width.saturating_sub(2).max(1);
  if spans.iter().all(|span| span.content.trim().is_empty()) {
    return Vec::new();
  }
  wrap_line(spans, content_width)
    .into_iter()
    .map(|wrapped| {
      let mut row: Line = vec![Span::raw(" ")];
      row.extend(wrapped);
      pad_line(row, width)
    })
    .collect()
}

pub(crate) fn agent_message_summary_line(
  direction: AgentMessageDirection,
  counterpart: &str,
  theme: &Theme,
) -> Line {
  mail_header(
    direction,
    counterpart,
    [theme.fg_span(ThemeColor::Muted, AGENT_MESSAGE_LABEL)],
    theme,
  )
}

fn mail_header<const N: usize>(
  direction: AgentMessageDirection,
  counterpart: &str,
  label: [Span; N],
  theme: &Theme,
) -> Line {
  let arrow = match direction {
    AgentMessageDirection::Received => crate::render::glyphs::DOWN,
    AgentMessageDirection::Sent | AgentMessageDirection::Queued => crate::render::glyphs::UP,
  };
  let mut row = Line::with_capacity(N + 4);
  row.push(theme.fg_span(ThemeColor::Success, crate::render::glyphs::MAIL));
  row.push(Span::raw(" "));
  row.extend(label);
  row.push(theme.fg_span(ThemeColor::Dim, crate::render::glyphs::SEP));
  row.push(theme.fg_span(ThemeColor::Dim, format!("{arrow} {counterpart}")));
  row
}

pub(crate) fn render_agent_message(
  row: &AgentMessageRow,
  detail: Detail,
  theme: &Theme,
  width: usize,
  leading: bool,
) -> Vec<Line> {
  let mut out = card_rows(leading);
  if let Some(forward) = &row.forward {
    out.extend(text_rows(
      &forward_summary_line(forward, &row.counterpart, theme),
      width,
    ));
    out.extend(agent_message_body(&forward.body(), theme, width));
  } else {
    let header = agent_message_summary_line(row.direction, &row.counterpart, theme);
    out.extend(text_rows(&header, width));
    if detail.tool_output_expanded() {
      out.extend(agent_message_body(&row.message, theme, width));
    }
  }
  out
}

pub(crate) fn forward_summary_line(
  forward: &crate::transcript::custom_message::forward::Forward,
  counterpart: &str,
  theme: &Theme,
) -> Line {
  let (label, kind_color) = forward.kind.presentation();
  mail_header(
    AgentMessageDirection::Received,
    counterpart,
    [
      theme.fg_span(kind_color, label),
      theme.fg_span(ThemeColor::Muted, " from you"),
    ],
    theme,
  )
}

pub(crate) fn agent_message_body(message: &str, theme: &Theme, width: usize) -> Vec<Line> {
  let safe_width = width.max(1);
  let text_width = width.saturating_sub(4).max(1);
  let body = theme.fg_style(ThemeColor::CustomMessageText);
  let lines = wrap_text(message, text_width);
  let dim = theme.fg_style(ThemeColor::Dim);
  lines
    .into_iter()
    .enumerate()
    .map(|(index, line)| {
      let mut row: Line = vec![Span::raw(" ")];
      if index == 0 {
        row.push(Span::styled(crate::render::glyphs::BRANCH.to_string(), dim));
      } else {
        row.push(Span::raw("   "));
      }
      for span in line {
        row.push(Span::styled(span.content, body));
      }
      truncate_line(&row, safe_width, "")
    })
    .collect()
}

pub(crate) fn truncate_text(text: &str, width: usize, ellipsis: &str) -> String {
  let line: Line = vec![Span::raw(text.to_string())];
  let truncated = truncate_line(&line, width, ellipsis);
  truncated
    .iter()
    .map(|s| s.content.as_str())
    .collect::<String>()
}

pub(crate) fn render_shell_completion(
  row: &ShellCompletionRow,
  detail: Detail,
  theme: &Theme,
  width: usize,
  leading: bool,
) -> Vec<Line> {
  let finished = |status: &str| {
    theme.fg_span(
      ThemeColor::Muted,
      format!(
        " {} Background shell command {status}",
        crate::render::glyphs::OK
      ),
    )
  };
  let header = match (row.exit_code, row.stopped_by) {
    (Some(0) | None, _) => finished("finished"),
    (Some(code), Some(stopper)) => finished(&format!(
      "stopped by {} - {}",
      stopper_name(stopper),
      exit_name(code)
    )),
    (Some(code), None) => theme.fg_span(
      ThemeColor::Error,
      format!(
        " {} Background shell command failed - exit {code}",
        crate::render::glyphs::FAIL
      ),
    ),
  };
  let header = truncate_line(&vec![header], width, "");
  let mut out = card_rows(leading);
  out.push(header);
  if detail.tool_output_expanded() {
    out.extend(crate::transcript::branch::branch_block(
      &vec![Span::raw(row.content.clone())],
      theme,
      width,
    ));
  }
  out
}

fn stopper_name(stopper: BashStopper) -> &'static str {
  match stopper {
    BashStopper::Agent => "the agent",
    BashStopper::User => "the user",
    BashStopper::Interrupt => "an interrupt",
  }
}

fn exit_name(code: i64) -> String {
  match code {
    -2 => "SIGINT".to_string(),
    -9 => "SIGKILL".to_string(),
    -15 => "SIGTERM".to_string(),
    other => format!("exit {other}"),
  }
}

pub(crate) fn render_custom_panel(row: &CustomPanelRow, theme: &Theme, width: usize) -> Vec<Line> {
  markdown_card(
    &vec![custom_message_label(&row.custom_type, theme)],
    Some(&row.content),
    Detail::All,
    theme,
    width,
    /*leading*/ true,
  )
}

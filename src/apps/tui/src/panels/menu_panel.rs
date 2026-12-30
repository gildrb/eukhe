use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::style::Style;
use crate::render::width::{str_width, truncate_line};
use crate::{Line, Span};

const FIELD_PROMPT: &str = "> ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MenuSegment<'a> {
  pub text: &'a str,
  pub color: Option<ThemeColor>,
}

impl<'a> MenuSegment<'a> {
  pub fn muted(text: &'a str) -> Self {
    Self { text, color: None }
  }

  pub fn themed(color: ThemeColor, text: &'a str) -> Self {
    Self {
      text,
      color: Some(color),
    }
  }
}

fn reduce_trailing_segments<'a>(
  segments: &[MenuSegment<'a>],
  budget: usize,
) -> Vec<MenuSegment<'a>> {
  let mut current: Vec<MenuSegment> = segments
    .iter()
    .copied()
    .filter(|segment| !segment.text.is_empty())
    .collect();
  while current.len() > 1 && str_width(&segments_text(&current)) > budget {
    current.remove(0);
  }
  current
}

fn segments_text(segments: &[MenuSegment<'_>]) -> String {
  segments
    .iter()
    .map(|segment| segment.text)
    .collect::<Vec<&str>>()
    .join(crate::render::glyphs::SEP)
}

pub(crate) fn trailing_width(segments: &[MenuSegment<'_>], width: usize) -> usize {
  let inner_width = width.saturating_sub(2).max(1);
  let budget = inner_width.saturating_sub(5).max(1);
  let reduced = reduce_trailing_segments(segments, budget);
  if reduced.is_empty() {
    return 0;
  }
  str_width(&segments_text(&reduced)).min(budget)
}

pub(crate) fn trailing_spans(
  theme: &Theme,
  segments: &[MenuSegment<'_>],
  inner_width: usize,
) -> Line {
  let budget = inner_width.saturating_sub(5).max(1);
  let reduced = reduce_trailing_segments(segments, budget);
  if reduced.is_empty() {
    return Vec::new();
  }
  let mut line: Line = Vec::with_capacity(reduced.len() * 2);
  for (index, segment) in reduced.iter().enumerate() {
    if index > 0 {
      line.push(theme.fg_span(ThemeColor::Muted, crate::render::glyphs::SEP.to_string()));
    }
    if let Some(color) = segment.color {
      line.push(theme.fg_span(color, segment.text));
    } else {
      line.push(theme.fg_span(ThemeColor::Muted, segment.text));
    }
  }
  truncate_line(&line, budget, crate::render::glyphs::ELLIPSIS)
}

pub(crate) fn menu_row(
  theme: &Theme,
  width: usize,
  primary: Line,
  trailing: &[MenuSegment<'_>],
  selected: bool,
) -> Line {
  let inner_width = width.saturating_sub(2).max(1);
  let trailing = trailing_spans(theme, trailing, inner_width);
  let trailing_width = crate::render::width::line_width(&trailing);
  let gap = if trailing_width > 0 { 2 } else { 0 };
  let primary_width = inner_width.saturating_sub(trailing_width + gap).max(1);
  let mut primary = primary;
  if selected {
    primary = primary
      .into_iter()
      .map(|mut span| {
        span.style = span
          .style
          .add_modifier(crate::render::style::Modifier::BOLD);
        span
      })
      .collect();
  }
  let primary = truncate_line(&primary, primary_width, crate::render::glyphs::ELLIPSIS);
  let filler_width = inner_width
    .saturating_sub(crate::render::width::line_width(&primary))
    .saturating_sub(trailing_width);
  let mut row: Line = Vec::with_capacity(primary.len() + trailing.len() + 4);
  row.push(Span::raw(if selected {
    crate::render::glyphs::POINTER
  } else {
    " "
  }));
  row.push(Span::raw(" "));
  row.extend(primary);
  if filler_width > 0 {
    row.push(Span::raw(" ".repeat(filler_width)));
  }
  row.extend(trailing);
  finish_menu_row(theme, &row, width, selected)
}

fn finish_menu_row(theme: &Theme, row: &Line, width: usize, selected: bool) -> Line {
  let mut row = truncate_line(row, width, "");
  let used = crate::render::width::line_width(&row);
  if used < width {
    row.push(Span::raw(" ".repeat(width - used)));
  }
  if selected {
    let style = theme.soft_selection_style();
    row = row
      .into_iter()
      .map(|mut span| {
        span.style = span.style.patch(style);
        span
      })
      .collect();
  }
  row
}

pub(crate) fn plain_cell(text: &str, width: usize) -> String {
  crate::render::width::pad_cell(text, width)
}

pub(crate) fn scrub_controls(value: &str) -> String {
  value
    .chars()
    .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
    .collect::<String>()
}

pub(crate) fn status_dot(status: &str) -> (&'static str, ThemeColor) {
  match status {
    "running" | "active" => (crate::render::glyphs::DOT_ON, ThemeColor::Success),
    "idle" | "paused" => (crate::render::glyphs::DOT_HALF, ThemeColor::Warning),
    _ => (crate::render::glyphs::DOT_OFF, ThemeColor::Dim),
  }
}

pub(crate) const HUG_TRAILING: usize = 6;

pub(crate) const MIN_HUG_WIDTH: usize = 30;

pub(crate) fn hug_width(content_width: usize, width: usize) -> usize {
  (content_width + HUG_TRAILING).max(MIN_HUG_WIDTH).min(width)
}

/// Paint a selected row: truncate to `truncate_width`, pad out to
/// `pad_width` and patch the caller's selection style. An unselected row
/// is only truncated.
fn selected_row(
  row: &Line,
  selected: bool,
  truncate_width: usize,
  pad_width: usize,
  style: Style,
) -> Line {
  let mut row = truncate_line(row, truncate_width, "");
  if !selected {
    return row;
  }
  let used = crate::render::width::line_width(&row);
  if used < pad_width {
    row.push(Span::raw(" ".repeat(pad_width - used)));
  }
  row
    .into_iter()
    .map(|mut span| {
      span.style = span.style.patch(style);
      span
    })
    .collect()
}

/// One hug row: the content truncated to the pane, the selected row
/// padded to its band width and painted over the hug only -- the style
/// the CALLER passes (the activity surfaces pass the ONE shared
/// selection style, the operator's 2026-09-28 consistency rule: the
/// same one band color the hover paints and the dock's groups and
/// the agents view's rows carry), a little past the text, not the
/// whole terminal width.
pub(crate) fn hug_row(
  row: &Line,
  content_width: usize,
  selected: bool,
  width: usize,
  style: Style,
) -> Line {
  selected_row(row, selected, width, hug_width(content_width, width), style)
}

pub(crate) fn fill_row(row: &Line, selected: bool, width: usize, style: Style) -> Line {
  selected_row(row, selected, width, width, style)
}

pub(crate) fn rule_row(theme: &Theme, width: usize) -> Line {
  vec![theme.fg_span(
    ThemeColor::BorderMuted,
    crate::render::glyphs::RULE.repeat(width.max(1)),
  )]
}

pub(crate) fn search_field_lines(
  theme: &Theme,
  width: usize,
  value: &str,
  cursor: usize,
  focused: bool,
  placeholder: &str,
) -> Vec<Line> {
  let field = field_row(
    theme,
    width,
    value,
    cursor,
    focused,
    placeholder,
    true,
    false,
  );
  vec![rule_row(theme, width), field, rule_row(theme, width)]
}

/// Compose one field row: `" "` plus the optional `"> "` prompt, the
/// placeholder (focused caret either on its first character or on a
/// blank cell before it), or the rendered input; truncated and padded to
/// `width`.
#[allow(clippy::too_many_arguments)] // Field row composition needs its theme, geometry, value state, and mode.
fn field_row(
  theme: &Theme,
  width: usize,
  value: &str,
  cursor: usize,
  focused: bool,
  placeholder: &str,
  prompt: bool,
  caret_on_placeholder: bool,
) -> Line {
  let input_width = width.saturating_sub(2).max(1);
  let mut line: Line = vec![Span::raw(" ")];
  if prompt {
    line.push(Span::raw(FIELD_PROMPT));
  }
  if value.is_empty() {
    if caret_on_placeholder {
      // TS puts the caret on the first placeholder character, so the
      // field keeps the same left edge as the text above it.
      let mut characters = placeholder.chars();
      match characters.next() {
        Some(first) if focused => {
          line.push(Span::styled(
            first.to_string(),
            crate::render::style::Style::default()
              .add_modifier(crate::render::style::Modifier::REVERSED),
          ));
          line.push(theme.fg_span(ThemeColor::Dim, characters.as_str()));
        }
        _ => line.push(theme.fg_span(ThemeColor::Dim, placeholder)),
      }
    } else if focused {
      line.push(Span::styled(
        " ".to_string(),
        crate::render::style::Style::default()
          .add_modifier(crate::render::style::Modifier::REVERSED),
      ));
      line.push(theme.fg_span(ThemeColor::Dim, placeholder));
    } else {
      line.push(theme.fg_span(ThemeColor::Dim, placeholder));
    }
  } else {
    line.extend(input_render(theme, input_width, value, cursor, focused));
  }
  let mut line = truncate_line(&line, width, "");
  let used = crate::render::width::line_width(&line);
  if used < width {
    line.push(Span::raw(" ".repeat(width - used)));
  }
  line
}

pub(crate) fn login_field_row(
  theme: &Theme,
  width: usize,
  value: &str,
  cursor: usize,
  focused: bool,
  placeholder: &str,
) -> Line {
  field_row(
    theme,
    width,
    value,
    cursor,
    focused,
    placeholder,
    true,
    false,
  )
}

pub(crate) fn search_field_plain_row(
  theme: &Theme,
  width: usize,
  value: &str,
  cursor: usize,
  focused: bool,
  placeholder: &str,
) -> Line {
  field_row(
    theme,
    width,
    value,
    cursor,
    focused,
    placeholder,
    false,
    true,
  )
}

pub(crate) fn input_render(
  theme: &Theme,
  width: usize,
  value: &str,
  cursor: usize,
  focused: bool,
) -> Line {
  let _ = theme;
  let available_width = width.saturating_sub(FIELD_PROMPT.len());
  if available_width == 0 {
    return vec![Span::raw(FIELD_PROMPT)];
  }
  let cursor = cursor.min(value.chars().count());
  let total_width = str_width(value);
  let (visible, cursor_display) = if total_width < available_width {
    (value.to_string(), cursor)
  } else {
    let scroll_width = if cursor == value.chars().count() {
      available_width.saturating_sub(1)
    } else {
      available_width
    };
    let cursor_col = str_width(&value.chars().take(cursor).collect::<String>());
    let start_col = if cursor_col < scroll_width / 2 {
      0
    } else if cursor_col > total_width.saturating_sub(scroll_width / 2) {
      total_width.saturating_sub(scroll_width)
    } else {
      cursor_col.saturating_sub(scroll_width / 2)
    };
    scroll_window(value, start_col, scroll_width, cursor_col)
  };
  let chars: Vec<char> = visible.chars().collect();
  let before: String = chars[..cursor_display.min(chars.len())].iter().collect();
  let at = chars.get(cursor_display).copied().unwrap_or(' ');
  let after: String = if cursor_display < chars.len() {
    chars[cursor_display + 1..].iter().collect()
  } else {
    String::new()
  };
  let mut line = vec![Span::raw(before)];
  if focused {
    line.push(Span::styled(
      at.to_string(),
      crate::render::style::Style::default().add_modifier(crate::render::style::Modifier::REVERSED),
    ));
  } else {
    line.push(Span::raw(at.to_string()));
  }
  if !after.is_empty() {
    line.push(Span::raw(after));
  }
  line
}

fn scroll_window(
  value: &str,
  start_col: usize,
  width_cols: usize,
  cursor_col: usize,
) -> (String, usize) {
  let mut window = String::new();
  let mut caret = 0usize;
  let mut col = 0usize;
  for character in value.chars() {
    let character_width = str_width(&character.to_string());
    if window.is_empty() {
      if col + character_width <= start_col {
        col += character_width;
        continue;
      }
    } else if col >= start_col + width_cols {
      break;
    }
    if col < cursor_col {
      caret += 1;
    }
    window.push(character);
    col += character_width;
  }
  (window, caret)
}

pub(crate) fn menu_list_layout(
  viewport_rows: Option<usize>,
  preferred: usize,
  total: usize,
  reserved: usize,
  scroll_rows: usize,
) -> usize {
  let Some(rows) = viewport_rows else {
    return preferred;
  };
  let capacity = |extra: usize| rows.saturating_sub(reserved + extra);
  let without_scroll = capacity(0).min(preferred).max(1);
  let extra = if total > without_scroll {
    scroll_rows
  } else {
    0
  };
  if extra > 0 {
    capacity(extra).min(preferred).max(1)
  } else {
    without_scroll
  }
}

pub(crate) fn menu_next_selected(
  count: usize,
  selected: usize,
  page: usize,
  matches: impl Fn(&str) -> bool,
) -> Option<usize> {
  menu_move_selection(count, selected, page, true, matches)
}

/// The selection after a navigation key: up/down step by one (wrapping
/// at the ends when `wrap` is set), page up/down by `page`, clamped to
/// the list. An empty list reports the key handled without moving.
pub(crate) fn menu_move_selection(
  count: usize,
  selected: usize,
  page: usize,
  wrap: bool,
  matches: impl Fn(&str) -> bool,
) -> Option<usize> {
  let page = isize::try_from(page).unwrap_or(isize::MAX);
  let step: isize = if matches("tui.select.up") {
    -1
  } else if matches("tui.select.down") {
    1
  } else if matches("tui.select.pageUp") {
    -page
  } else if matches("tui.select.pageDown") {
    page
  } else {
    return None;
  };
  if count == 0 {
    return Some(selected);
  }
  let last = count - 1;
  Some(match step {
    -1 if selected == 0 && wrap => last,
    1 if selected == last && wrap => 0,
    _ => selected.saturating_add_signed(step).min(last),
  })
}

pub(crate) fn scroll_row(theme: &Theme, width: usize, position: usize, total: usize) -> Line {
  let line = vec![theme.fg_span(ThemeColor::Muted, format!("  ({position}/{total})"))];
  truncate_line(&line, width, "")
}

pub(crate) fn no_match_row(theme: &Theme, width: usize, message: &str) -> Line {
  let line = vec![
    Span::raw("  "),
    theme.fg_span(ThemeColor::Muted, message.to_string()),
  ];
  truncate_line(&line, width, "")
}

pub(crate) fn hint_row(theme: &Theme, width: usize, hint: &str) -> Line {
  let line = vec![
    Span::raw(" "),
    theme.fg_span(ThemeColor::Dim, hint.to_string()),
  ];
  truncate_line(&line, width, "")
}

pub(crate) fn key_hint(
  kb: &crate::input::keybindings::KeybindingsManager,
  bindings: &[&str],
  action: &str,
) -> Option<String> {
  let labels: Vec<String> = bindings
    .iter()
    .filter_map(|binding| kb.first_label(binding))
    .collect();
  if labels.is_empty() {
    return None;
  }
  Some(format!("{} {action}", labels.join("/")))
}

pub(crate) fn detail_row(width: usize, content: &Line) -> Line {
  crate::render::width::pad_line(
    truncate_line(content, width, crate::render::glyphs::ELLIPSIS),
    width,
  )
}

pub(crate) fn action_row(
  theme: &Theme,
  width: usize,
  label: &str,
  description: &str,
  selected: bool,
) -> Line {
  let mut row = vec![Span::raw(if selected {
    crate::render::glyphs::POINTER
  } else {
    " "
  })];
  row.push(Span::raw(" "));
  if selected {
    row.push(theme.bold(Span::raw(label.to_string())));
  } else {
    row.push(theme.fg_span(ThemeColor::Text, label.to_string()));
  }
  row.push(theme.fg_span(ThemeColor::Dim, format!("  {description}")));
  hug_row(
    &row,
    str_width(label) + 2 + 2 + str_width(description),
    selected,
    width,
    theme.selection_row_style(),
  )
}

pub(crate) fn pane_header_lines(
  theme: &Theme,
  width: usize,
  title: &str,
  counts: &[(ThemeColor, String)],
  subtitle: Option<&str>,
) -> Vec<Line> {
  let mut title_row = vec![
    Span::raw("  "),
    theme.fg_span(ThemeColor::Text, title.to_string()),
  ];
  if !counts.is_empty() {
    let joined_width = counts
      .iter()
      .map(|(_, text)| str_width(text) + 3)
      .sum::<usize>()
      .saturating_sub(3);
    let gap = width
      .saturating_sub(2 + title.chars().count() + 2 + joined_width)
      .max(2);
    title_row.push(Span::raw(" ".repeat(gap)));
    for (index, (color, text)) in counts.iter().enumerate() {
      if index > 0 {
        title_row.push(theme.fg_span(ThemeColor::Muted, crate::render::glyphs::SEP.to_string()));
      }
      title_row.push(theme.fg_span(*color, text.clone()));
    }
  }
  let mut lines = vec![rule_row(theme, width), truncate_line(&title_row, width, "")];
  if let Some(subtitle) = subtitle.filter(|subtitle| !subtitle.is_empty()) {
    let line = vec![
      Span::raw("  "),
      theme.fg_span(ThemeColor::Muted, subtitle.to_string()),
    ];
    lines.push(truncate_line(&line, width, ""));
  }
  lines.push(Vec::new());
  lines
}

pub(crate) fn pane_footer(
  mut lines: Vec<Line>,
  theme: &Theme,
  width: usize,
  error: Option<&str>,
  hint: &str,
) -> Vec<Line> {
  let row = |color, text| {
    truncate_line(
      &vec![Span::raw("  "), theme.fg_span(color, text)],
      width,
      "",
    )
  };
  if let Some(message) = error {
    lines.push(Vec::new());
    lines.push(row(ThemeColor::Error, format!("Error: {message}")));
  }
  lines.push(Vec::new());
  lines.push(row(ThemeColor::Dim, hint.to_owned()));
  lines.push(Vec::new());
  lines
}

#[cfg(test)]
mod tests;

use crate::style::Style;
use crate::theme::{Theme, ThemeColor};
use crate::width::{str_width, truncate_line};
use crate::{Line, Span};

/// The field prompt (TS `Input` renders `"> "`).
const FIELD_PROMPT: &str = "> ";

/// One right-aligned trailing segment of a menu row: `text` joined into the
/// row's trailing cluster, colored by the theme when the surface carries a
/// status vocabulary (mcp connection states), muted otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MenuSegment<'a> {
  pub text: &'a str,
  pub color: Option<ThemeColor>,
}

impl<'a> MenuSegment<'a> {
  /// A muted segment (the TS `MenuRow` inline trailing).
  pub fn muted(text: &'a str) -> Self {
    Self { text, color: None }
  }

  /// A status segment with its theme color.
  pub fn themed(color: ThemeColor, text: &'a str) -> Self {
    Self {
      text,
      color: Some(color),
    }
  }
}

/// Trailing segments are joined with `" * "` and shrink from the front when
/// the row is too narrow (TS `reduceInlineTrailingSegments`).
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
    .join(crate::glyphs::SEP)
}

/// Rendered width of a trailing cluster at the given row width, mirroring how
/// the row degrades and truncates it (TS `getInlineTrailingWidth`). Pickers
/// use this to budget row content.
pub(crate) fn trailing_width(segments: &[MenuSegment<'_>], width: usize) -> usize {
  let inner_width = width.saturating_sub(2).max(1);
  let budget = inner_width.saturating_sub(5).max(1);
  let reduced = reduce_trailing_segments(segments, budget);
  if reduced.is_empty() {
    return 0;
  }
  str_width(&segments_text(&reduced)).min(budget)
}

/// Render the trailing cluster: segments joined with `" * "`, shrunk from
/// the front and truncated to the row's trailing budget (TS
/// `MenuRow.getInlineTrailing`); each segment carries its own theme color,
/// muted by default.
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
      line.push(theme.fg_span(ThemeColor::Muted, crate::glyphs::SEP.to_string()));
    }
    if let Some(color) = segment.color {
      line.push(theme.fg_span(color, segment.text));
    } else {
      line.push(theme.fg_span(ThemeColor::Muted, segment.text));
    }
  }
  truncate_line(&line, budget, crate::glyphs::ELLIPSIS)
}

/// One inline menu row (TS `MenuRow.renderContent`, inline mode): the `>`
/// marker, the primary cell, a filler gap, and the trailing cluster flush to
/// the right edge. Selected rows carry the soft selection background.
pub(crate) fn menu_row(
  theme: &Theme,
  width: usize,
  primary: Line,
  trailing: &[MenuSegment<'_>],
  selected: bool,
) -> Line {
  // Trailing rows run flush to the right edge; the trailing cell leaves a
  // two-column gap after the primary cell.
  let inner_width = width.saturating_sub(2).max(1);
  let trailing = trailing_spans(theme, trailing, inner_width);
  let trailing_width = crate::width::line_width(&trailing);
  let gap = if trailing_width > 0 { 2 } else { 0 };
  let primary_width = inner_width.saturating_sub(trailing_width + gap).max(1);
  let mut primary = primary;
  if selected {
    primary = primary
      .into_iter()
      .map(|mut span| {
        span.style = span.style.add_modifier(crate::style::Modifier::BOLD);
        span
      })
      .collect();
  }
  let primary = truncate_line(&primary, primary_width, crate::glyphs::ELLIPSIS);
  // The filler centers the trailing cluster against the right edge.
  let filler_width = inner_width
    .saturating_sub(crate::width::line_width(&primary))
    .saturating_sub(trailing_width);
  let mut row: Line = Vec::with_capacity(primary.len() + trailing.len() + 4);
  row.push(Span::raw(if selected {
    crate::glyphs::POINTER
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

/// The shared row finish: truncate to the width, pad so the selection
/// band spans the row, and patch the soft selection background.
fn finish_menu_row(theme: &Theme, row: &Line, width: usize, selected: bool) -> Line {
  let mut row = truncate_line(row, width, "");
  // Pad to the full width so the selection band spans the row.
  let used = crate::width::line_width(&row);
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

/// One plain-text cell truncated and padded to its column budget by
/// display width (wide glyphs never overflow into the next column; no
/// ellipsis -- the tables stay aligned, and the detail drill-ins carry
/// the full text).
pub(crate) fn plain_cell(text: &str, width: usize) -> String {
  crate::width::pad_cell(text, width)
}

/// Non-newline control characters become spaces (ANSI/OSC sequences in
/// daemon- or process-supplied text can never execute terminal control
/// operations when rendered); newlines stay for the wraps.
pub(crate) fn scrub_controls(value: &str) -> String {
  value
    .chars()
    .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
    .collect::<String>()
}

/// The status-dot vocabulary (the operator's 2026-09-23 directive; TS
/// `subagent-summary-line`'s counts box `* running / o idle /
/// o inactive`): the filled circle rides the live states (running,
/// active), the half circle the waiting ones (idle, paused), the open
/// circle the dead ones. The glyph is the state at a glance; the
/// surface's word rides beside it.
pub(crate) fn status_dot(status: &str) -> (&'static str, ThemeColor) {
  match status {
    "running" | "active" => (crate::glyphs::DOT_ON, ThemeColor::Success),
    "idle" | "paused" => (crate::glyphs::DOT_HALF, ThemeColor::Warning),
    _ => (crate::glyphs::DOT_OFF, ThemeColor::Dim),
  }
}

/// How far the selection hug trails past the text (TS
/// `OnboardingChoiceComponent`'s `ROW_TRAILING`).
pub(crate) const HUG_TRAILING: usize = 6;

/// The selection hug's floor (TS `MIN_ROW_WIDTH`).
pub(crate) const MIN_HUG_WIDTH: usize = 30;

/// The selected row's wash width (TS `OnboardingChoiceComponent.render`'s
/// `rowWidth`): the content plus a little trailing pad, floored at
/// [`MIN_HUG_WIDTH`] and capped at the pane width -- never the full-width
/// band of the plain menu rows.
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
  let used = crate::width::line_width(&row);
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

/// The selected row's wash spans the full frame width (the agents-view
/// treatment, the operator's 2026-09-24 "table fills the width" ruling):
/// the row is truncated to the frame width and padded out to it, so the
/// selection reads as one full-width table surface while the columns
/// themselves keep their content-hug geometry.
/// The full-width mirror of [`hug_row`]: the selected row pads to the
/// frame width and paints the CALLER's style (the activity surfaces
/// pass the ONE shared selection style -- the operator's 2026-09-28
/// consistency rule).
pub(crate) fn fill_row(row: &Line, selected: bool, width: usize, style: Style) -> Line {
  selected_row(row, selected, width, width, style)
}

/// The full-width horizontal rule (TS `MenuSearchInput`'s inline-mode
/// border rows): the subtle border grammar every menu bar carries.
pub(crate) fn rule_row(theme: &Theme, width: usize) -> Line {
  vec![theme.fg_span(
    ThemeColor::BorderMuted,
    crate::glyphs::RULE.repeat(width.max(1)),
  )]
}

/// The inline search field (TS `MenuSearchInput.render`, inline mode): a
/// full-width border rule, the field row, a border rule. The field is the
/// single-line input with its `"> "` prompt; an empty field shows the dim
/// placeholder with the caret on its first cell when focused.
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
            crate::style::Style::default().add_modifier(crate::style::Modifier::REVERSED),
          ));
          line.push(theme.fg_span(ThemeColor::Dim, characters.as_str()));
        }
        _ => line.push(theme.fg_span(ThemeColor::Dim, placeholder)),
      }
    } else if focused {
      line.push(Span::styled(
        " ".to_string(),
        crate::style::Style::default().add_modifier(crate::style::Modifier::REVERSED),
      ));
      line.push(theme.fg_span(ThemeColor::Dim, placeholder));
    } else {
      line.push(theme.fg_span(ThemeColor::Dim, placeholder));
    }
  } else {
    line.extend(input_render(theme, input_width, value, cursor, focused));
  }
  let mut line = truncate_line(&line, width, "");
  let used = crate::width::line_width(&line);
  if used < width {
    line.push(Span::raw(" ".repeat(width - used)));
  }
  line
}

/// The login dialog's paste field (TS `MenuSearchInput("Paste value",
/// true, true)` -- inline + plain, the `> ` prompt kept): one full-width
/// row with the prompt, no enclosing rules -- the rules read as clutter
/// inside the login panel.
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

/// The prompt-less field row (TS `MenuSearchInput`'s inline + plain +
/// hidePrompt call: `" "` + the field, no `> ` prompt -- the onboarding
/// picker marks selection with its own caret): one full-width line for
/// surfaces that own their selection language.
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

/// One input render (TS `Input.render`): the visible slice of the value with
/// the caret (a reversed cell) at the cursor. Callers draw the prompt.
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
  // Cursor position in characters, clamped to the value.
  let cursor = cursor.min(value.chars().count());
  let total_width = str_width(value);
  let (visible, cursor_display) = if total_width < available_width {
    (value.to_string(), cursor)
  } else {
    // Horizontal scroll: keep the caret visible, centered otherwise.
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
      crate::style::Style::default().add_modifier(crate::style::Modifier::REVERSED),
    ));
  } else {
    line.push(Span::raw(at.to_string()));
  }
  if !after.is_empty() {
    line.push(Span::raw(after));
  }
  line
}

/// The input's visible window (TS `String.prototype.slice`, which is
/// column-based in the reference): the window starts at the first
/// character reaching the display-column offset -- a wide character
/// straddling the left edge renders whole, never split -- ends before the
/// first that would cross the right edge, and returns the caret's
/// character index inside the window (the boundary's position). ASCII
/// content reduces to the plain character slice.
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

/// The inline list's visible-row count (TS `getMenuListLayout`, inline
/// shape: one row per item, no list padding, one scroll-indicator row when
/// the window cannot show everything).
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

/// The select-key step of a pageable menu list: up/down step by one, page
/// up/down by `page`, first/last row wrap to the other end; an empty list
/// reports the key handled without moving.
///
/// Returns `None` when the key is not a select key, so the caller keeps
/// its normal typing path.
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

/// The scroll-indicator status row: the selection's position in the full
/// list, `  (n/m)` muted, aligned with the rows' inner column. Menus show
/// it once the window cannot hold every item (model picker, mcp view,
/// completion dropdown). Like every status row, it truncates to the
/// frame width, so a narrow overlay never spills past its dock.
pub(crate) fn scroll_row(theme: &Theme, width: usize, position: usize, total: usize) -> Line {
  let line = vec![theme.fg_span(ThemeColor::Muted, format!("  ({position}/{total})"))];
  truncate_line(&line, width, "")
}

/// The no-match status row: `  {message}` muted, aligned with the rows'
/// inner column, shown when a filter empties the list. Like every status
/// row, it truncates to the frame width.
pub(crate) fn no_match_row(theme: &Theme, width: usize, message: &str) -> Line {
  let line = vec![
    Span::raw("  "),
    theme.fg_span(ThemeColor::Muted, message.to_string()),
  ];
  truncate_line(&line, width, "")
}

/// The key-hint status row: ` {hint}` dim, truncated to the frame width.
/// Each surface composes its own hint text (its key vocabulary); the row's
/// look is the shared grammar.
pub(crate) fn hint_row(theme: &Theme, width: usize, hint: &str) -> Line {
  let line = vec![
    Span::raw(" "),
    theme.fg_span(ThemeColor::Dim, hint.to_string()),
  ];
  truncate_line(&line, width, "")
}

/// One hint segment: the resolved bindings' labels joined with `/` plus the
/// action (TS `keyHint`). An action whose binding is unconfigured is
/// omitted -- the hint never advertises a key the surface does not handle.
pub(crate) fn key_hint(
  kb: &crate::keybindings::KeybindingsManager,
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

/// One detail-block row: the selected item's metadata under the list,
/// truncated to the frame width (marked) and padded to the full row; the
/// content's own spans carry the color and leading indent.
pub(crate) fn detail_row(width: usize, content: &Line) -> Line {
  crate::width::pad_line(
    truncate_line(content, width, crate::glyphs::ELLIPSIS),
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
    crate::glyphs::POINTER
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
        title_row.push(theme.fg_span(ThemeColor::Muted, crate::glyphs::SEP.to_string()));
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
#[path = "menu_panel_tests.rs"]
mod tests;

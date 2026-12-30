use crate::preferences::theme::{Theme, ThemeBg, ThemeColor};
use crate::render::style::{Modifier, Style};
use crate::render::width::{line_width, str_width, truncate_line, truncate_to_width};
use crate::status::chrome::ChromeState;
use crate::{Line, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
  #[default]
  Terminal,
  Studio,
}

const COLUMN_MAX: usize = 100;
const BUBBLE_SHARE: usize = 75;
pub(crate) const PLACEHOLDER: &str = "Message eukhe, / for commands";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Column {
  pub(crate) margin: usize,
  pub(crate) width: usize,
}

pub(crate) fn column(width: usize) -> Column {
  let inner = width.saturating_sub(2).clamp(1, COLUMN_MAX);
  Column {
    margin: width.saturating_sub(inner) / 2,
    width: inner,
  }
}

pub(crate) fn shift(rows: Vec<Line>, margin: usize) -> Vec<Line> {
  rows
    .into_iter()
    .map(|row| {
      let mut shifted = vec![Span::raw(" ".repeat(margin))];
      shifted.extend(row);
      shifted
    })
    .collect()
}

fn on_surface(row: &Line, fill: Style, width: usize) -> Line {
  let row = truncate_line(row, width, "");
  let used = line_width(&row);
  let mut out: Line = row
    .into_iter()
    .map(|span| {
      if span.style.bg.is_none() {
        Span::styled(span.content, span.style.patch(fill))
      } else {
        span
      }
    })
    .collect();
  out.push(Span::styled(" ".repeat(width.saturating_sub(used)), fill));
  out
}

pub(crate) fn title_bar(chrome: &ChromeState, theme: &Theme, width: usize) -> Line {
  let fill = theme.bg_style(ThemeBg::ToolPanelBg);
  let title_style = theme
    .fg_style(ThemeColor::Text)
    .add_modifier(Modifier::BOLD);
  let brand = "eukhe ";
  let room = width.saturating_sub(str_width(brand) + 2);
  let title = truncate_to_width(
    chrome.session_name.as_deref().unwrap_or("New chat"),
    room,
    crate::render::glyphs::ELLIPSIS,
  );
  let gap = width.saturating_sub(1 + str_width(&title) + str_width(brand));
  on_surface(
    &vec![
      Span::raw(" "),
      Span::styled(title, title_style),
      Span::raw(" ".repeat(gap)),
      Span::styled(brand.to_string(), theme.fg_style(ThemeColor::Dim)),
    ],
    fill,
    width,
  )
}

pub(crate) fn user_bubble(
  text: &str,
  theme: &Theme,
  code_block_indent: &str,
  width: usize,
) -> Vec<Line> {
  let widest = (width * BUBBLE_SHARE / 100).max(12).min(width);
  let natural = text.lines().map(str_width).max().unwrap_or(0) + 4;
  let bubble = natural.min(widest);
  let fill = theme.bg_style(ThemeBg::UserMessageBg);
  let pad = vec![Span::styled(" ".repeat(bubble), fill)];
  let mut rows = vec![pad.clone()];
  rows.extend(crate::transcript::chat::render_user_block(
    text,
    theme,
    code_block_indent,
    bubble,
  ));
  rows.push(pad);
  shift(rows, width - bubble)
}

pub(crate) fn work_log(rows: Vec<Line>, theme: &Theme) -> Vec<Line> {
  let gutter = theme.fg_style(ThemeColor::BorderMuted);
  rows
    .into_iter()
    .map(|row| {
      if row.is_empty() {
        return row;
      }
      let mut out = vec![Span::styled(
        format!(" {} ", crate::render::glyphs::BAR),
        gutter,
      )];
      out.extend(row);
      out
    })
    .collect()
}

pub(crate) const WORK_LOG_INDENT: usize = 3;

pub(crate) fn composer(
  editor: Vec<Line>,
  cursor: Option<(usize, usize)>,
  status: Line,
  theme: &Theme,
  width: usize,
) -> (Vec<Line>, Option<(usize, usize)>) {
  let fill = theme.bg_style(ThemeBg::ToolPanelBg);
  let inner = width.saturating_sub(2);
  let blank = || vec![Span::styled(" ".repeat(width), fill)];
  let padded = |row: Line| {
    let mut out = vec![Span::styled(" ".to_string(), fill)];
    out.extend(on_surface(&row, fill, inner));
    out.push(Span::styled(" ".to_string(), fill));
    out
  };
  let mut rows = vec![blank()];
  rows.extend(editor.into_iter().map(padded));
  rows.push(blank());
  rows.push(padded(status));
  rows.push(blank());
  (rows, cursor.map(|(row, col)| (row + 1, col + 1)))
}

pub(crate) fn composer_inner(width: usize) -> usize {
  width.saturating_sub(2)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramStatus {
  Idle,
  Working,
  Blocked,
  Done,
}

impl ProgramStatus {
  #[must_use]
  pub fn next(self, now: ProgramStatus) -> ProgramStatus {
    match (self, now) {
      (
        ProgramStatus::Working | ProgramStatus::Blocked | ProgramStatus::Done,
        ProgramStatus::Idle,
      ) => ProgramStatus::Done,
      (_, now) => now,
    }
  }

  #[must_use]
  pub fn report(self, title: Option<&str>) -> String {
    use base64::Engine as _;
    let state = match self {
      ProgramStatus::Idle => "idle",
      ProgramStatus::Working => "working",
      ProgramStatus::Blocked => "blocked:kind=permission",
      ProgramStatus::Done => "done",
    };
    let title = title.map_or_default(|title| {
      let clean: String = title.chars().filter(|c| !c.is_control()).collect();
      format!(
        ":title={}",
        base64::engine::general_purpose::STANDARD.encode(clean)
      )
    });
    format!("\x1b]7501;state={state}:app=eukhe{title}\x1b\\")
  }
}

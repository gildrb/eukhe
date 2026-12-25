use serde_json::Value;

use super::ipython_details::format_duration;
use super::ToolCallCard;
use crate::element::{Element, Fit, Inline, Status};
use crate::rows::Gutter;
use crate::theme::{Theme, ThemeColor};
use crate::width::{str_width, truncate_to_width, wrap_line};
use crate::Span;

/// The row's left margin: the status mark sits on the step gutter.
pub(super) const MARGIN: usize = Gutter::Step.mark_col();

/// The column the rows below the summary start at.
const BODY_COLUMN: usize = Gutter::ToolQuote.mark_col();

/// The least width the argument summary keeps when a long error summary
/// competes for the row.
const MIN_ARGUMENT_WIDTH: usize = 12;

/// The gap between the tool name and its argument.
const NAME_GAP: &str = "  ";

/// The lines a failed call shows of its output before the cut, and after.
const FAILED_HEAD_LINES: usize = 2;
const FAILED_TAIL_LINES: usize = 3;

/// One summary row: the tool name, its argument after a two-space gap,
/// then the result parts `SEP`-joined. The argument summary shrinks first
/// when the row is wider than the pane; the error summary shrinks next;
/// the rest is fixed.
pub(super) struct SummaryRow<'a> {
  pub(super) status: Status,
  pub(super) name: &'a str,
  /// The one-line argument summary (the command, the path, the pattern).
  pub(super) argument: String,
  /// The result summary (`12 lines`, `+6 -2`, `exit 1`), in `role`.
  pub(super) results: Vec<(String, ThemeColor)>,
  pub(super) duration: Option<String>,
  /// The error summary (the error type or its first line).
  pub(super) error: Option<String>,
}

/// Both native and Python summaries separate the first part from the
/// tool name by two spaces, then use a dim separator.
pub(super) struct SummaryParts(Vec<Inline>);

impl SummaryParts {
  pub(super) fn new(status: Status, name: &str) -> Self {
    Self(vec![
      Inline::Status { status },
      Inline::plain(" "),
      Inline::role(name, ThemeColor::Muted),
    ])
  }

  pub(super) fn push(&mut self, text: String, role: ThemeColor) {
    self.0.push(if self.0.len() == 3 {
      Inline::plain(NAME_GAP)
    } else {
      Inline::role(crate::glyphs::SEP, ThemeColor::Dim)
    });
    self.0.push(Inline::role(text, role));
  }

  pub(super) fn element(self) -> Element {
    Element::Inset {
      left: MARGIN,
      child: Box::new(Element::text(Fit::Keep, self.0)),
    }
  }
}

impl SummaryRow<'_> {
  /// The row as one element, fitted to `width`.
  pub(super) fn element(self, width: usize) -> Element {
    let SummaryRow {
      status,
      name,
      argument,
      results,
      duration,
      error,
    } = self;
    let sep = crate::glyphs::SEP;
    let mut tail: Vec<(String, ThemeColor)> = results;
    if let Some(duration) = duration {
      tail.push((duration, ThemeColor::Dim));
    }
    let sep_width = str_width(sep);
    let gap_width = str_width(NAME_GAP);
    // The first part after the name follows the two-space gap, every
    // later one a separator.
    let lead_width = |index: usize| if index == 0 { gap_width } else { sep_width };
    let has_argument = !argument.is_empty();
    let first_tail = usize::from(has_argument);
    // The status mark's two cells plus the space before the name.
    let fixed: usize = crate::element::STATUS_MARK_WIDTH
      + 1
      + str_width(name)
      + tail
        .iter()
        .enumerate()
        .map(|(index, (text, _))| lead_width(index + first_tail) + str_width(text))
        .sum::<usize>();
    let budget = width.saturating_sub(MARGIN + fixed);
    let error_lead = lead_width(first_tail + tail.len());
    let error_width = error
      .as_ref()
      .map_or(0, |text| error_lead + str_width(text));
    // The argument keeps at least `MIN_ARGUMENT_WIDTH` cells against a
    // long error; the error takes what the argument leaves.
    let argument_budget = if has_argument {
      let room = budget
        .saturating_sub(error_width)
        .max(MIN_ARGUMENT_WIDTH + gap_width)
        .min(budget);
      (gap_width + str_width(&argument)).min(room)
    } else {
      0
    };
    let error_budget = budget.saturating_sub(argument_budget);

    let mut parts = SummaryParts::new(status, name);
    if argument_budget > gap_width {
      parts.push(
        truncate_to_width(
          &argument,
          argument_budget - gap_width,
          crate::glyphs::ELLIPSIS,
        ),
        ThemeColor::Muted,
      );
    }
    for (text, role) in tail {
      parts.push(text, role);
    }
    // A row too narrow to show more than the ellipsis drops the error
    // text; the `x` mark still says the call failed.
    let error_room = error_budget.saturating_sub(error_lead);
    if let Some(error) = error.filter(|_| error_room > str_width(crate::glyphs::ELLIPSIS)) {
      parts.push(
        truncate_to_width(&error, error_room, crate::glyphs::ELLIPSIS),
        ThemeColor::Error,
      );
    }
    parts.element()
  }
}

/// The card's run time, from the live execution clock: `12ms`, `3.2s`.
/// `None` until the card started or while it still runs.
pub(super) fn duration(card: &ToolCallCard) -> Option<String> {
  card.final_result()?;
  let started = card.started_at?;
  let ended = card.ended_at?;
  let elapsed = ended.saturating_duration_since(started);
  Some(format_duration(elapsed.as_secs_f64() * 1000.0))
}

/// The output's non-blank line count as a result summary: `12 lines`
/// (`1 line`); `None` for an empty output.
pub(super) fn line_count(text: &str) -> Option<String> {
  let count = text.lines().filter(|line| !line.trim().is_empty()).count();
  match count {
    0 => None,
    1 => Some("1 line".to_string()),
    count => Some(format!("{count} lines")),
  }
}

/// Blank body lines keep a cell in the surrounding text's color.
pub(super) fn body_text(line: &str, role: ThemeColor) -> Inline {
  Inline::role(if line.is_empty() { " " } else { line }, role)
}

/// The first non-blank line of a multi-line argument (the command, the
/// patch), whitespace-trimmed.
pub(super) fn first_line(text: &str) -> &str {
  text
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or_default()
}

/// A string argument of the call, `None` when absent or not a string.
pub(super) fn string_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
  args.get(key).and_then(Value::as_str)
}

/// A row below the summary, at the tool quote column; wrapped rows keep
/// the column.
pub(super) fn body_row(body: Vec<Inline>) -> Element {
  Element::Inset {
    left: BODY_COLUMN,
    child: Box::new(Element::Row {
      gutter: Vec::new(),
      body,
    }),
  }
}

/// The call's arguments as `key: value` rows below the summary, the keys
/// in `skip` left out: a string value as it is (its later lines under its
/// first), any other value as compact JSON.
pub(super) fn argument_rows(rows: &mut Vec<Element>, args: &Value, skip: &[&str]) {
  let Value::Object(args) = args else {
    if !args.is_null() {
      rows.push(body_row(vec![Inline::role(
        args.to_string(),
        ThemeColor::Muted,
      )]));
    }
    return;
  };
  for (key, value) in args.iter().filter(|(key, _)| !skip.contains(&key.as_str())) {
    let label = format!("{key}: ");
    let indent = " ".repeat(str_width(&label));
    let compact;
    let text = match value {
      Value::String(text) => text.as_str(),
      value => {
        compact = value.to_string();
        compact.as_str()
      }
    };
    for (index, line) in text.split('\n').enumerate() {
      let gutter = if index == 0 {
        Inline::role(label.as_str(), ThemeColor::Dim)
      } else {
        Inline::plain(indent.as_str())
      };
      rows.push(Element::Inset {
        left: BODY_COLUMN,
        child: Box::new(Element::Row {
          gutter: vec![gutter],
          body: vec![body_text(line, ThemeColor::Muted)],
        }),
      });
    }
  }
}

/// The output behind the tool quote bar, every line; wrapped rows keep
/// the bar.
pub(super) fn output_rows(
  rows: &mut Vec<Element>,
  text: &str,
  role: ThemeColor,
  theme: &Theme,
  width: usize,
) {
  quote(rows, text.split('\n'), role, theme, width);
}

/// A failed call's output behind the tool quote bar: its first
/// [`FAILED_HEAD_LINES`] and last [`FAILED_TAIL_LINES`] lines, with a
/// `... +N lines (Ctrl+O)` row between them for the lines left out.
pub(super) fn failed_output_rows(rows: &mut Vec<Element>, text: &str, theme: &Theme, width: usize) {
  let body_width = Gutter::ToolQuote.body_width(width);
  let lines = text.split('\n');
  let count = lines.clone().count();
  let cap = |line: &str| truncate_to_width(line, body_width, crate::glyphs::ELLIPSIS);
  if count <= FAILED_HEAD_LINES + FAILED_TAIL_LINES {
    quote(rows, lines.map(cap), ThemeColor::Muted, theme, width);
    return;
  }
  let hidden = format!(
    "{} +{} lines (Ctrl+O)",
    crate::glyphs::ELLIPSIS,
    count - FAILED_HEAD_LINES - FAILED_TAIL_LINES
  );
  quote(
    rows,
    lines.clone().take(FAILED_HEAD_LINES).map(cap),
    ThemeColor::Muted,
    theme,
    width,
  );
  quote(rows, std::iter::once(hidden), ThemeColor::Dim, theme, width);
  quote(
    rows,
    lines.skip(count - FAILED_TAIL_LINES).map(cap),
    ThemeColor::Muted,
    theme,
    width,
  );
}

fn quote<T: Into<String>>(
  rows: &mut Vec<Element>,
  lines: impl Iterator<Item = T>,
  role: ThemeColor,
  theme: &Theme,
  width: usize,
) {
  let style = theme.fg_style(role);
  let body_width = Gutter::ToolQuote.body_width(width);
  for line in lines {
    let body = wrap_line(&vec![Span::styled(line, style)], body_width);
    rows.extend(
      Gutter::ToolQuote
        .place(None, body, theme, width)
        .into_iter()
        .map(Element::line),
    );
  }
}

#[cfg(test)]
#[path = "summary_tests.rs"]
mod tests;

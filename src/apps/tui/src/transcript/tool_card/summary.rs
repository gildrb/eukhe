use serde_json::Value;

use super::ipython_details::format_duration;
use super::{ToolCallCard, ToolRun};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::element::{Element, Fit, Inline, Status};
use crate::render::rows::Gutter;
use crate::render::width::{capped_width, str_width, truncate_to_width, wrap_line};
use crate::Span;

pub(super) const MARGIN: usize = Gutter::Step.mark_col();

const BODY_COLUMN: usize = Gutter::ToolQuote.mark_col();

const MIN_ARGUMENT_WIDTH: usize = 12;

const NAME_GAP: &str = "  ";

const FAILED_HEAD_LINES: usize = 2;
const FAILED_TAIL_LINES: usize = 3;

pub(super) struct SummaryRow<'a> {
  pub(super) status: Status,
  pub(super) name: &'a str,
  pub(super) argument: String,
  pub(super) results: Vec<(String, ThemeColor)>,
  pub(super) duration: Option<String>,
  pub(super) error: Option<String>,
}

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
      Inline::role(crate::render::glyphs::SEP, ThemeColor::Dim)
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
  pub(super) fn element(self, width: usize) -> Element {
    let SummaryRow {
      status,
      name,
      argument,
      results,
      duration,
      error,
    } = self;
    let sep = crate::render::glyphs::SEP;
    let mut tail: Vec<(String, ThemeColor)> = results;
    if let Some(duration) = duration {
      tail.push((duration, ThemeColor::Dim));
    }
    let sep_width = str_width(sep);
    let gap_width = str_width(NAME_GAP);
    let lead_width = |index: usize| if index == 0 { gap_width } else { sep_width };
    let has_argument = !argument.is_empty();
    let first_tail = usize::from(has_argument);
    let fixed: usize = crate::render::element::STATUS_MARK_WIDTH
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
      .map_or(0, |text| error_lead + capped_width(text, budget));
    let argument_budget = if has_argument {
      let room = budget
        .saturating_sub(error_width)
        .max(MIN_ARGUMENT_WIDTH + gap_width)
        .min(budget);
      (gap_width + capped_width(&argument, room)).min(room)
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
          crate::render::glyphs::ELLIPSIS,
        ),
        ThemeColor::Muted,
      );
    }
    for (text, role) in tail {
      parts.push(text, role);
    }
    let error_room = error_budget.saturating_sub(error_lead);
    if let Some(error) = error.filter(|_| error_room > str_width(crate::render::glyphs::ELLIPSIS)) {
      parts.push(
        truncate_to_width(&error, error_room, crate::render::glyphs::ELLIPSIS),
        ThemeColor::Error,
      );
    }
    parts.element()
  }
}

pub(super) fn duration(card: &ToolCallCard) -> Option<String> {
  let (started, ended) = match &card.run {
    ToolRun::Queued | ToolRun::Running { .. } | ToolRun::Streaming { .. } => return None,
    ToolRun::Settled {
      started_at,
      ended_at,
      ..
    }
    | ToolRun::Aborted {
      started_at,
      ended_at,
      ..
    } => (*started_at, *ended_at),
  };
  let started = started?;
  let elapsed = ended.saturating_duration_since(started);
  Some(format_duration(elapsed.as_secs_f64() * 1000.0))
}

pub(super) fn line_count(text: &str) -> Option<String> {
  let count = text.lines().filter(|line| !line.trim().is_empty()).count();
  match count {
    0 => None,
    1 => Some("1 line".to_string()),
    count => Some(format!("{count} lines")),
  }
}

pub(super) fn body_text(line: &str, role: ThemeColor) -> Inline {
  Inline::role(if line.is_empty() { " " } else { line }, role)
}

pub(super) fn first_line(text: &str) -> &str {
  text
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or_default()
}

pub(super) fn string_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
  args.get(key).and_then(Value::as_str)
}

pub(super) fn body_row(body: Vec<Inline>) -> Element {
  Element::Inset {
    left: BODY_COLUMN,
    child: Box::new(Element::Row {
      gutter: Vec::new(),
      body,
    }),
  }
}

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

pub(super) fn output_rows(
  rows: &mut Vec<Element>,
  text: &str,
  role: ThemeColor,
  theme: &Theme,
  width: usize,
) {
  quote(rows, text.split('\n'), role, theme, width);
}

pub(super) fn failed_output_rows(rows: &mut Vec<Element>, text: &str, theme: &Theme, width: usize) {
  let body_width = Gutter::ToolQuote.body_width(width);
  let lines = text.split('\n');
  let count = lines.clone().count();
  let cap = |line: &str| truncate_to_width(line, body_width, crate::render::glyphs::ELLIPSIS);
  if count <= FAILED_HEAD_LINES + FAILED_TAIL_LINES {
    quote(rows, lines.map(cap), ThemeColor::Muted, theme, width);
    return;
  }
  let hidden = format!(
    "{} +{} lines (Ctrl+O)",
    crate::render::glyphs::ELLIPSIS,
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

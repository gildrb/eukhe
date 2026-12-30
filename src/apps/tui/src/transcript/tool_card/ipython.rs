mod output;

use output::CellOutput;
use serde_json::Value;

use super::ipython_details::{
  format_duration, is_agent_message_receipt, parse_sent_agent_message, read_background_shell,
  read_job, BackgroundShell, IpythonDetails, IpythonError,
};
use super::layout::images;
use super::summary::{SummaryParts, MARGIN};
use super::{highlight, ToolCallCard};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::code_preview::{
  parse_ipython_bash_cell, preview_bash_command, preview_ipython_code, python_statement_lines,
  CodePreviewLanguage,
};
use crate::render::element::{self, Element, Fit, Inline, Status, Tick};
use crate::render::width::str_width;
use crate::transcript::chat::Detail;
use crate::transcript::custom_message::AgentMessageDirection;
use crate::transcript::error_summary::{normalize_error_details, summarize_error_details};
use crate::Line;

const OUTPUT_INDENT: &str = "   ";

struct Cell<'a> {
  card: &'a ToolCallCard,
  code: &'a str,
  details: IpythonDetails,
  background: Option<BackgroundShell>,
}

impl<'a> Cell<'a> {
  fn new(card: &'a ToolCallCard) -> Self {
    let code = card.args["code"].as_str().unwrap_or_default().trim_end();
    let raw = card.result().map_or(&Value::Null, |r| &r.details);
    Self {
      card,
      code,
      details: IpythonDetails::parse(raw),
      background: read_background_shell(code, raw),
    }
  }

  fn is_error(&self) -> bool {
    self.card.wire_error() || self.details.status.as_deref() == Some("error")
  }

  fn status(&self) -> Status {
    let card = self.card;
    if let (false, Some(background)) = (card.result_is_partial(), &self.background) {
      return match background.exit_code {
        Some(0) => Status::Done,
        Some(_) => Status::Error,
        None => Status::Running,
      };
    }
    if self.is_error() {
      return Status::Error;
    }
    let details = &self.details;
    if details.status.as_deref() == Some("aborted") {
      return Status::Aborted;
    }
    if card.result_is_partial() {
      return Status::Running;
    }
    if card.started()
      || details.status.is_some()
      || details.error.is_some()
      || !details.sent_agent_messages.is_empty()
      || card.result().is_some_and(|r| !r.content.is_empty())
    {
      Status::Done
    } else {
      Status::Queued
    }
  }
}

pub(super) fn failed(card: &ToolCallCard) -> bool {
  Cell::new(card).status() == Status::Error
}

#[must_use]
pub fn render(
  card: &ToolCallCard,
  frame: usize,
  detail: Detail,
  theme: &Theme,
  width: usize,
  show_images: bool,
) -> Vec<Line> {
  let cell = Cell::new(card);
  let output = CellOutput::new(&cell);
  let bash = parse_ipython_bash_cell(cell.code);
  let body = bash.as_ref().map_or(cell.code, |cell| cell.body.as_str());
  let input = body.lines().filter(|line| !line.trim().is_empty()).count();

  let mut rows = vec![collapsed_line(
    &cell,
    input,
    output.visible_lines,
    bash.is_some(),
  )];
  let expanded = detail.tool_output_expanded();
  if expanded {
    render_code(&mut rows, cell.code, bash.is_some(), theme);
  }
  render_sent_agent_messages(&mut rows, &cell.details, expanded, theme, width);
  if expanded {
    output.render(&cell, &mut rows, show_images);
    rows.extend(images(card.result(), show_images, theme));
  }
  element::render(&Element::Column(rows), theme, width, Tick(frame))
}

fn collapsed_line(cell: &Cell<'_>, input: usize, output: usize, is_bash_cell: bool) -> Element {
  let details = &cell.details;
  let card = cell.card;
  let dominant = details
    .bash_commands
    .as_ref()
    .filter(|bash| bash.lines * BASH_DOMINANCE_DIVISOR >= input);
  let preview = dominant.map_or_else(
    || preview_ipython_code(cell.code),
    |bash| preview_bash_command(&bash.first),
  );
  let language_label = match preview.language {
    CodePreviewLanguage::Bash => "bash",
    CodePreviewLanguage::Python if dominant.is_some() => "bash",
    CodePreviewLanguage::Python if is_bash_cell => "bash - python",
    CodePreviewLanguage::Python => "python",
  };
  let mut parts = SummaryParts::new(cell.status(), language_label);
  if !preview.text.is_empty() {
    parts.push(preview.text, ThemeColor::Dim);
  } else if dominant.is_none() && !card.started() {
    parts.push("waiting for code".to_string(), ThemeColor::Dim);
  }
  if let Some(bash) = dominant.filter(|bash| bash.count > 1) {
    parts.push(format!("+{} more", bash.count - 1), ThemeColor::Dim);
  }
  if let Some(counts) = line_counts(input, output) {
    parts.push(counts, ThemeColor::Dim);
  }
  if let Some(job) = job_part(card, details) {
    parts.push(job, ThemeColor::Muted);
  }
  if let Some(duration) = details.duration_ms {
    let label = if cell.background.is_some() {
      format!("cell {}", format_duration(duration))
    } else {
      format_duration(duration)
    };
    parts.push(label, ThemeColor::Dim);
  }
  if let (false, Some(ename)) = (card.result_is_partial(), &details.error_ename) {
    parts.push(ename.clone(), ThemeColor::Error);
  }
  if let Some(exit_code) = cell
    .background
    .as_ref()
    .and_then(|shell| shell.exit_code)
    .filter(|&code| code != 0)
  {
    parts.push(format!("exit {exit_code}"), ThemeColor::Error);
  }
  parts.element()
}

fn job_part(card: &ToolCallCard, details: &IpythonDetails) -> Option<String> {
  let job = details.job.as_ref()?;
  match (details.status.as_deref(), card.result_is_partial()) {
    (Some("detached"), false) => Some(format!("job {}", job.id)),
    (Some("waiting"), true) => Some(format!("waiting on {}", job.id)),
    (Some(_) | None, true | false) => None,
  }
}

#[must_use]
pub fn waited_job(card: &ToolCallCard) -> Option<eukhe_types::daemon::WaitingJob> {
  let result = card
    .result()
    .filter(|_| card.result_is_partial() && card.name.is_python())?;
  if result.details["status"].as_str() != Some("waiting") {
    return None;
  }
  read_job(&result.details["job"])
}

const BASH_DOMINANCE_DIVISOR: usize = 2;

fn line_counts(input: usize, output: usize) -> Option<String> {
  let mut segments: Vec<String> = Vec::new();
  if input > 0 {
    segments.push(format!("{} {input}", crate::render::glyphs::UP));
  }
  if output > 0 {
    segments.push(format!("{} {output}", crate::render::glyphs::DOWN));
  }
  if segments.is_empty() {
    None
  } else {
    Some(format!("{} lines", segments.join(" ")))
  }
}

fn is_magic_line(statement: &str) -> bool {
  statement.trim_start().starts_with('!')
}

fn render_code(rows: &mut Vec<Element>, code: &str, is_bash_cell: bool, theme: &Theme) {
  let branch = || vec![Inline::role(crate::render::glyphs::BRANCH, ThemeColor::Dim)];
  if code.is_empty() {
    rows.push(wrapped(
      branch(),
      vec![Inline::role("waiting for code", ThemeColor::Muted)],
    ));
    return;
  }
  let mut highlighted = if is_bash_cell {
    Vec::new()
  } else {
    highlight::highlight_python(code, &highlight::SyntaxPalette::from_theme(theme))
  }
  .into_iter();
  let statements = python_statement_lines(code);
  for (index, raw_line) in code.split('\n').enumerate() {
    let gutter = if index == 0 {
      branch()
    } else {
      vec![Inline::plain(OUTPUT_INDENT)]
    };
    let highlighted_line = highlighted.next();
    let statement = statements.get(index).map_or("", String::as_str);
    let magic = is_magic_line(statement) || parse_ipython_bash_cell(statement).is_some();
    let body: Vec<Inline> = if is_bash_cell || magic {
      vec![Inline::role(raw_line, ThemeColor::BashMode)]
    } else {
      highlighted_line.map_or_else(
        || vec![Inline::role(raw_line, ThemeColor::MdCodeBlock)],
        |line| line.into_iter().map(Inline::from).collect(),
      )
    };
    let body = if body.is_empty() {
      vec![Inline::plain(" ")]
    } else {
      body
    };
    rows.push(wrapped(gutter, body));
  }
}

fn render_sent_agent_messages(
  rows: &mut Vec<Element>,
  details: &IpythonDetails,
  expanded: bool,
  theme: &Theme,
  width: usize,
) {
  for sent in details
    .sent_agent_messages
    .iter()
    .filter_map(parse_sent_agent_message)
  {
    if expanded {
      rows.push(Element::blank());
    }
    let direction = if sent.delivered {
      AgentMessageDirection::Sent
    } else {
      AgentMessageDirection::Queued
    };
    let summary = crate::transcript::custom_message::render::agent_message_summary_line(
      direction,
      &sent.counterpart,
      theme,
    );
    rows.push(Element::Inset {
      left: MARGIN,
      child: Box::new(Element::text(
        Fit::Ellipsis,
        summary.into_iter().map(Inline::from).collect(),
      )),
    });
    if expanded {
      let shift = MARGIN - 1;
      rows.extend(
        crate::transcript::custom_message::render::agent_message_body(
          &sent.message,
          theme,
          width.saturating_sub(shift),
        )
        .into_iter()
        .map(|line| Element::Inset {
          left: shift,
          child: Box::new(Element::line(line)),
        }),
      );
    }
  }
}

fn wrapped(gutter: Vec<Inline>, body: Vec<Inline>) -> Element {
  Element::Inset {
    left: MARGIN,
    child: Box::new(Element::Row { gutter, body }),
  }
}

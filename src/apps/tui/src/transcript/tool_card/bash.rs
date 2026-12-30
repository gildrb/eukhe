use serde_json::Value;

use super::layout::NativeBody;
use super::summary::{body_row, duration, first_line, line_count, string_arg, SummaryRow};
use super::{panel_status, ToolCallCard, ToolResultView};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::element::{self, Element, Inline, Status, Tick};
use crate::transcript::chat::Detail;
use crate::transcript::error_summary::summarize_error_details;
use crate::Line;

#[must_use]
pub fn render(
  card: &ToolCallCard,
  frame: usize,
  detail: Detail,
  theme: &Theme,
  width: usize,
  show_images: bool,
) -> Vec<Line> {
  let script = script(card);
  let result = card.result();
  let borrowed = if detail.tool_output_expanded() {
    None
  } else {
    result.and_then(|result| result.collapsed_text(show_images))
  };
  let owned;
  let output = if let Some(output) = borrowed {
    output
  } else {
    owned = result.map_or_default(|result| result.text_output(show_images));
    owned.as_str()
  };
  let output = output.trim();
  let summary = summary_row(card, script, output);
  let column =
    NativeBody::Bash { script, output }.column(card, summary, detail, theme, width, show_images);
  element::render(&column, theme, width, Tick(frame))
}

pub(super) fn script_rows(rows: &mut Vec<Element>, script: Option<&str>, output: &str) {
  let echoed = output.starts_with("$ ");
  for (index, line) in script
    .filter(|script| !script.is_empty() && !echoed)
    .into_iter()
    .flat_map(|script| script.split('\n'))
    .enumerate()
  {
    let text = if index == 0 {
      format!("$ {line}")
    } else {
      format!("  {line}")
    };
    rows.push(body_row(vec![Inline::role(text, ThemeColor::BashMode)]));
  }
}

fn script(card: &ToolCallCard) -> Option<&str> {
  string_arg(&card.args, "script").or_else(|| string_arg(&card.args, "command"))
}

pub(super) const DETAIL_KEYS: &[&str] = &["status", "end", "truncation", "fullOutputPath"];

enum Outcome<'a> {
  NonzeroExit(i64),
  Refused(&'a str),
  Detached,
  Other,
}

fn outcome(result: &ToolResultView) -> Outcome<'_> {
  if result.details.get("status").and_then(Value::as_str) == Some("detached") {
    return Outcome::Detached;
  }
  let end = &result.details["end"];
  match end.get("kind").and_then(Value::as_str) {
    Some("refused") => Outcome::Refused(
      end
        .get("refusal")
        .and_then(Value::as_str)
        .unwrap_or("refused"),
    ),
    Some("finished" | "exited") => end
      .get("status")
      .and_then(Value::as_i64)
      .filter(|&code| code != 0)
      .map_or(Outcome::Other, Outcome::NonzeroExit),
    Some(_) | None => Outcome::Other,
  }
}

pub(super) fn failed(card: &ToolCallCard) -> bool {
  card.result().is_some_and(|result| {
    result.is_error
      || matches!(
        outcome(result),
        Outcome::NonzeroExit(_) | Outcome::Refused(_)
      )
  })
}

fn summary_row<'a>(card: &'a ToolCallCard, script: Option<&str>, output: &str) -> SummaryRow<'a> {
  let argument = match script {
    Some(script) => first_line(script).to_string(),
    None if card.args.get("script").is_some() || card.args.get("command").is_some() => {
      "[invalid arg]".to_string()
    }
    None => String::new(),
  };
  let mut status = panel_status(card);
  let mut results = Vec::new();
  let mut error = None;
  if let Some(count) = line_count(output) {
    results.push((count, ThemeColor::Dim));
  }
  if let Some(result) = card.final_result() {
    let failure = match outcome(result) {
      Outcome::NonzeroExit(code) => Some(format!("exit {code}")),
      Outcome::Refused(refusal) => Some(refusal.replace('_', " ")),
      Outcome::Detached => {
        results.push(("detached".to_string(), ThemeColor::Dim));
        None
      }
      Outcome::Other => None,
    };
    if let Some(reason) = failure {
      status = Status::Error;
      results.push((reason, ThemeColor::Error));
    } else if result.is_error && output.is_empty() {
      error = Some(summarize_error_details(output));
    }
  }
  SummaryRow {
    status,
    name: "bash",
    argument,
    results,
    duration: duration(card),
    error,
  }
}

pub(super) fn truncation_warning(result: &ToolResultView) -> Option<String> {
  let details = &result.details;
  let path = details["fullOutputPath"].as_str().filter(|p| !p.is_empty());
  let mut warnings = Vec::new();
  if let Some(path) = path {
    warnings.push(format!("Full output: {path}"));
  }
  let truncation = &details["truncation"];
  if let (Some(true), Some(output), Some(total)) = (
    truncation["truncated"].as_bool(),
    truncation["outputLines"].as_u64(),
    truncation["totalLines"].as_u64(),
  ) {
    warnings.push(if truncation["truncatedBy"].as_str() == Some("lines") {
      format!("Truncated: showing {output} of {total} lines")
    } else {
      let max_bytes = truncation["maxBytes"]
        .as_u64()
        .unwrap_or(eukhe_types::output::DEFAULT_MAX_BYTES) as usize;
      format!(
        "Truncated: {output} lines shown ({} limit)",
        super::format_size(max_bytes)
      )
    });
  }
  (!warnings.is_empty()).then(|| format!("[{}]", warnings.join(". ")))
}

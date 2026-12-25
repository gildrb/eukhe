use super::summary::{body_row, body_text, duration, string_arg, SummaryRow};
use super::{panel_status, ToolCallCard};
use crate::custom_message::forward::Forward;
use crate::element::{self, Element, Tick};
use crate::error_summary::summarize_error_details;
use crate::theme::{Theme, ThemeColor};
use crate::Line;

/// The card's rows (one body at every detail: what went is never folded).
#[must_use]
pub fn render(card: &ToolCallCard, frame: usize, theme: &Theme, width: usize) -> Vec<Line> {
  let forward = card
    .result
    .as_ref()
    .and_then(|result| Forward::from_details(&result.details));
  let kind = forward.as_ref().map_or_else(
    || {
      string_arg(&card.args, "kind")
        .unwrap_or(if card.name == crate::tool_card::ToolName::WorkerAssign {
          "task"
        } else {
          ""
        })
        .to_string()
    },
    |forward| forward.kind.label().to_lowercase(),
  );
  let worker = forward
    .as_ref()
    .and_then(|forward| forward.worker.as_deref())
    .or_else(|| string_arg(&card.args, "worker"))
    .unwrap_or("worker");
  let error = card
    .final_result()
    .filter(|result| result.is_error)
    .map(|result| summarize_error_details(result.text_output(false).trim()));
  let argument = if kind.is_empty() {
    format!("{} {worker}", crate::glyphs::ARROW)
  } else {
    format!("{kind} {} {worker}", crate::glyphs::ARROW)
  };
  let mut rows = vec![SummaryRow {
    status: panel_status(card),
    name: card.name.as_str(),
    argument,
    results: Vec::new(),
    duration: duration(card),
    error,
  }
  .element(width)];
  let body = if let Some(forward) = &forward {
    forward.body()
  } else {
    {
      string_arg(&card.args, "note").map_or_default(|note| format!("[note from main] {note}"))
    }
  };
  if !body.is_empty() {
    for line in body.split('\n') {
      rows.push(body_row(vec![body_text(
        line,
        ThemeColor::CustomMessageText,
      )]));
    }
  }
  element::render(&Element::Column(rows), theme, width, Tick(frame))
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;

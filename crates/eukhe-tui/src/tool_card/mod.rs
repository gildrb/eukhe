pub mod bash;
mod diff;
pub mod generic;
#[cfg(test)]
mod golden_tests;
pub mod highlight;
pub mod ipython;
pub mod ipython_details;
mod layout;
mod summary;
pub mod worker;

use std::time::Instant;

use serde_json::Value;

use crate::chat::Detail;
use crate::element::Status;
use crate::theme::{Theme, ThemeColor};
use crate::{Line, Span};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolCallCard {
  pub id: String,
  pub name: ToolName,
  pub args: Value,
  pub started: bool,
  pub started_at: Option<Instant>,
  pub ended_at: Option<Instant>,
  pub result: Option<ToolResultView>,
  pub result_partial: bool,
  pub aborted: bool,
}

impl ToolCallCard {
  fn final_result(&self) -> Option<&ToolResultView> {
    self.result.as_ref().filter(|_| !self.result_partial)
  }

  fn wire_error(&self) -> bool {
    self.result.as_ref().is_some_and(|result| result.is_error)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolName {
  Python,
  Ipython,
  Bash,
  Edit,
  WorkerAssign,
  WorkerForward,
  Other(String),
}

impl Default for ToolName {
  fn default() -> Self {
    Self::Other(String::new())
  }
}

impl ToolName {
  #[must_use]
  pub fn as_str(&self) -> &str {
    match self {
      Self::Python => "python",
      Self::Ipython => "ipython",
      Self::Bash => "bash",
      Self::Edit => "edit",
      Self::WorkerAssign => "worker_assign",
      Self::WorkerForward => "worker_forward",
      Self::Other(name) => name,
    }
  }

  #[must_use]
  pub fn is_python(&self) -> bool {
    matches!(self, Self::Python | Self::Ipython)
  }

  fn parse(name: impl AsRef<str> + Into<String>) -> Self {
    match name.as_ref() {
      "python" => Self::Python,
      "ipython" => Self::Ipython,
      "bash" => Self::Bash,
      "edit" => Self::Edit,
      "worker_assign" => Self::WorkerAssign,
      "worker_forward" => Self::WorkerForward,
      _ => Self::Other(name.into()),
    }
  }
}

impl From<&str> for ToolName {
  fn from(name: &str) -> Self {
    Self::parse(name)
  }
}

impl From<String> for ToolName {
  fn from(name: String) -> Self {
    Self::parse(name)
  }
}

impl std::fmt::Display for ToolName {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.as_str())
  }
}

pub(crate) fn content_block_value(block: &eukhe_types::ai::UserContentBlock) -> Value {
  serde_json::json!(block)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolResultView {
  pub content: Vec<Value>,
  pub details: Value,
  pub is_error: bool,
}

impl ToolResultView {
  #[must_use]
  pub fn new(tool_name: &str, output: &eukhe_types::daemon::ToolOutput, is_error: bool) -> Self {
    Self {
      content: output.content.iter().map(content_block_value).collect(),
      details: card_details(tool_name, output.details.as_ref()),
      is_error,
    }
  }

  pub fn text_output(&self, show_images: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    for block in &self.content {
      match block.get("type").and_then(Value::as_str) {
        Some("text") => parts.push(
          crate::error_summary::normalize_error_details(
            block
              .get("text")
              .and_then(Value::as_str)
              .unwrap_or_default(),
          )
          .replace('\r', ""),
        ),
        Some("image") if !show_images => parts.push(hidden_image_text(block)),
        _ => {}
      }
    }
    parts.join("\n")
  }
}

pub(super) fn hidden_image_text(block: &Value) -> String {
  let mime = block
    .get("mimeType")
    .and_then(Value::as_str)
    .unwrap_or("image/unknown");
  crate::terminal_image::image_fallback(mime, None, None)
}

pub(crate) fn image_block_size_text(block: &Value) -> String {
  format_size(image_block_bytes(block))
}

pub(crate) fn image_block_bytes(block: &Value) -> usize {
  block
    .get("elidedBytes")
    .and_then(Value::as_u64)
    .map_or_else(
      || {
        block
          .get("data")
          .and_then(Value::as_str)
          .map_or(0, str::len)
      },
      |bytes| bytes as usize,
    )
}

#[must_use]
pub(crate) fn card_details(tool_name: &str, details: Option<&Value>) -> Value {
  let keys: &[&str] = match tool_name {
    "python" | "ipython" | "worker_assign" | "worker_forward" => {
      return details.cloned().unwrap_or(Value::Null);
    }
    "bash" => bash::DETAIL_KEYS,
    "edit" => generic::EDIT_DETAIL_KEYS,
    _ => return Value::Null,
  };
  match details {
    Some(Value::Object(details)) => Value::Object(
      keys
        .iter()
        .filter_map(|key| details.get_key_value(*key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect(),
    ),
    _ => Value::Null,
  }
}

#[must_use]
pub fn render_tool_card(
  card: &ToolCallCard,
  frame: usize,
  detail: Detail,
  theme: &Theme,
  width: usize,
  show_images: bool,
) -> Vec<Line> {
  match card.name {
    ToolName::Python | ToolName::Ipython => {
      ipython::render(card, frame, detail, theme, width, show_images)
    }
    ToolName::Bash => bash::render(card, frame, detail, theme, width, show_images),
    ToolName::WorkerAssign | ToolName::WorkerForward => worker::render(card, frame, theme, width),
    ToolName::Edit | ToolName::Other(_) => {
      generic::render(card, frame, detail, theme, width, show_images)
    }
  }
}

#[must_use]
pub(crate) fn marks_failed(card: &ToolCallCard) -> bool {
  match card.name {
    ToolName::Python | ToolName::Ipython => ipython::failed(card),
    ToolName::Bash => bash::failed(card),
    ToolName::Edit | ToolName::WorkerAssign | ToolName::WorkerForward | ToolName::Other(_) => {
      card.wire_error()
    }
  }
}

pub(crate) fn panel_status(card: &ToolCallCard) -> Status {
  if card.wire_error() {
    Status::Error
  } else if card.final_result().is_some() {
    Status::Done
  } else if card.started {
    Status::Running
  } else {
    Status::Queued
  }
}

#[must_use]
pub fn format_size(bytes: usize) -> String {
  if bytes < 1024 {
    format!("{bytes}B")
  } else if bytes < 1024 * 1024 {
    format!("{:.1}KB", bytes as f64 / 1024.0)
  } else {
    format!("{:.1}MB", bytes as f64 / (1024.0 * 1024.0))
  }
}

pub(crate) fn image_rows(
  result: Option<&ToolResultView>,
  show_images: bool,
  theme: &Theme,
) -> Vec<Line> {
  let fallback = theme.fg_style(ThemeColor::ToolOutput);
  let mut rows: Vec<Line> = Vec::new();
  for block in eligible_image_blocks(result, show_images) {
    rows.push(vec![Span::styled(
      format!(
        "{}{}",
        " ".repeat(crate::rows::Gutter::ToolQuote.mark_col()),
        image_block_row_text(block)
      ),
      fallback,
    )]);
  }
  rows
}

pub(crate) fn image_block_row_text(block: &Value) -> String {
  let mime = block
    .get("mimeType")
    .and_then(Value::as_str)
    .unwrap_or("image/unknown");
  let dimensions = image_block_dimensions(block);
  match dimensions {
    Some(dimensions) => format!(
      "[{mime} - {}x{}]",
      dimensions.width_px, dimensions.height_px
    ),
    None => format!("[{mime} - {} omitted]", image_block_size_text(block)),
  }
}

pub(crate) fn image_block_dimensions(
  block: &Value,
) -> Option<crate::terminal_image::ImageDimensions> {
  if let (Some(width), Some(height)) = (
    block.get("widthPx").and_then(Value::as_u64),
    block.get("heightPx").and_then(Value::as_u64),
  ) {
    return Some(crate::terminal_image::ImageDimensions {
      width_px: width as u32,
      height_px: height as u32,
    });
  }
  match (
    block.get("data").and_then(Value::as_str),
    block.get("mimeType").and_then(Value::as_str),
  ) {
    (Some(data), Some(mime)) => crate::terminal_image::get_image_dimensions_prefix(
      data,
      mime,
      crate::terminal_image::IMAGE_DIMENSIONS_PREFIX_BYTES,
    ),
    _ => None,
  }
}

fn eligible_image_blocks(
  result: Option<&ToolResultView>,
  show_images: bool,
) -> impl Iterator<Item = &Value> {
  result
    .into_iter()
    .flat_map(|result| result.content.iter())
    .filter(move |block| {
      show_images
        && block.get("type").and_then(Value::as_str) == Some("image")
        && block.get("data").and_then(Value::as_str).is_some()
        && block.get("mimeType").and_then(Value::as_str).is_some()
    })
}

#[cfg(test)]
mod tests {
  use super::*;

  pub(super) fn theme() -> crate::theme::Theme {
    use crate::theme::{ColorMode, Theme};
    Theme::builtin("forge", ColorMode::TrueColor)
  }

  fn text_of(line: &Line) -> String {
    line.iter().map(|s| s.content.as_str()).collect()
  }

  pub(super) fn flat(rows: &[Line]) -> Vec<String> {
    rows
      .iter()
      .map(|row| text_of(row).trim_end().to_owned())
      .collect()
  }

  pub(super) fn tiny_png(width: u32, height: u32) -> String {
    use base64::Engine;
    let mut bytes = vec![0x89, b'P', b'N', b'G'];
    bytes.extend(vec![0u8; 12]);
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    base64::engine::general_purpose::STANDARD.encode(bytes)
  }

  #[test]
  fn a_card_keeps_only_the_details_its_shell_reads() {
    let read = serde_json::json!({ "rendered": "1:a", "text": "a", "path": "f" });
    assert_eq!(card_details("read", Some(&read)), Value::Null);
    let bash = serde_json::json!({
        "version": "bash@1",
        "steps": [{ "command": "ls" }],
        "end": { "kind": "finished", "status": 0 },
        "fullOutputPath": "/tmp/out",
    });
    assert_eq!(
      card_details("bash", Some(&bash)),
      serde_json::json!({
          "end": { "kind": "finished", "status": 0 },
          "fullOutputPath": "/tmp/out",
      })
    );
    let edit = serde_json::json!({ "files": [{ "path": "f", "diff": "+a" }], "rendered": "x" });
    assert_eq!(
      card_details("edit", Some(&edit)),
      serde_json::json!({ "files": [{ "path": "f", "diff": "+a" }] })
    );
    assert_eq!(card_details("python", Some(&read)), read);
    assert_eq!(card_details("bash", None), Value::Null);
  }

  fn image_result(data: &str, mime: &str) -> Option<ToolResultView> {
    Some(ToolResultView {
      content: vec![
        serde_json::json!({ "type": "text", "text": "done" }),
        serde_json::json!({ "type": "image", "data": data, "mimeType": mime }),
      ],
      details: serde_json::Value::Null,
      is_error: false,
    })
  }

  #[test]
  fn shown_image_rows_render_metadata_without_materializing_the_payload() {
    let payload = format!("{}{}{}", tiny_png(64, 32), "A".repeat(4096), "!".repeat(64));
    let result = image_result(&payload, "image/png");
    let rows = image_rows(result.as_ref(), true, &theme());
    let flat: Vec<String> = rows.iter().map(text_of).collect();
    assert_eq!(flat, vec!["      [image/png - 64x32]".to_string()]);
    assert!(flat.iter().all(|row| !row.contains("AAAA")));
  }

  #[test]
  fn shown_image_rows_render_the_size_placeholder_when_the_header_does_not_parse() {
    let payload = "x".repeat(186_328);
    let result = image_result(&payload, "image/jpeg");
    let rows = image_rows(result.as_ref(), true, &theme());
    let flat: Vec<String> = rows.iter().map(text_of).collect();
    assert_eq!(
      flat,
      vec!["      [image/jpeg - 182.0KB omitted]".to_string()]
    );
  }

  #[test]
  fn elided_payloads_render_the_size_placeholder_from_the_marker() {
    let result = Some(ToolResultView {
      content: vec![serde_json::json!({
          "type": "image",
          "data": "",
          "mimeType": "image/jpeg",
          "elidedBytes": 186_328
      })],
      details: serde_json::Value::Null,
      is_error: false,
    });
    let rows = image_rows(result.as_ref(), true, &theme());
    let flat: Vec<String> = rows.iter().map(text_of).collect();
    assert_eq!(
      flat,
      vec!["      [image/jpeg - 182.0KB omitted]".to_string()]
    );
  }

  #[test]
  fn hidden_image_text_never_parses_the_payload_or_the_marker() {
    let view = ToolResultView {
      content: vec![serde_json::json!({
          "type": "image",
          "data": tiny_png(64, 32),
          "mimeType": "image/png"
      })],
      ..Default::default()
    };
    assert_eq!(view.text_output(false), "[Image: [image/png]]");

    let elided = ToolResultView {
      content: vec![serde_json::json!({
          "type": "image",
          "data": "",
          "mimeType": "image/jpeg",
          "elidedBytes": 186_328
      })],
      ..Default::default()
    };
    assert_eq!(elided.text_output(false), "[Image: [image/jpeg]]");
  }

  #[test]
  fn non_string_data_blocks_render_no_rows() {
    let result = Some(ToolResultView {
      content: vec![serde_json::json!({
          "type": "image",
          "data": null,
          "mimeType": "image/png"
      })],
      details: serde_json::Value::Null,
      is_error: false,
    });
    assert_eq!(image_rows(result.as_ref(), true, &theme()).len(), 0);
    let elided = Some(ToolResultView {
      content: vec![serde_json::json!({
          "type": "image",
          "data": "",
          "mimeType": "image/png",
          "elidedBytes": 500 * 1024
      })],
      details: serde_json::Value::Null,
      is_error: false,
    });
    assert_eq!(image_rows(elided.as_ref(), true, &theme()).len(), 1);
  }

  #[test]
  fn panel_status_settles_on_error_even_while_partial() {
    let mut card = ToolCallCard {
      name: "bash".into(),
      started: true,
      ..Default::default()
    };
    card.result = Some(ToolResultView {
      is_error: true,
      ..Default::default()
    });
    card.result_partial = true;
    assert_eq!(panel_status(&card), Status::Error);
    card.result_partial = false;
    assert_eq!(panel_status(&card), Status::Error);
    card.result = Some(ToolResultView::default());
    assert_eq!(panel_status(&card), Status::Done);
    card.result = None;
    assert_eq!(panel_status(&card), Status::Running);
    card.started = false;
    assert_eq!(panel_status(&card), Status::Queued);
  }
}

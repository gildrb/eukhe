pub mod bash;
mod diff;
pub mod generic;
pub mod highlight;
pub mod ipython;
pub mod ipython_details;
mod layout;
mod summary;
pub mod worker;

use std::borrow::Cow;
use std::time::Instant;

use serde_json::Value;

use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::element::Status;
use crate::transcript::chat::Detail;
use crate::{Line, Span};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolCallCard {
  pub id: String,
  pub name: ToolName,
  pub args: Value,
  pub run: ToolRun,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum ToolRun {
  #[default]
  Queued,
  Running {
    started_at: Option<Instant>,
  },
  Streaming {
    started_at: Option<Instant>,
    result: ToolResultView,
  },
  Settled {
    started_at: Option<Instant>,
    ended_at: Instant,
    result: ToolResultView,
  },
  Aborted {
    started_at: Option<Instant>,
    ended_at: Instant,
    result: ToolResultView,
  },
}

impl ToolCallCard {
  #[must_use]
  pub fn start(mut self, now: Instant) -> Self {
    self.run = match self.run {
      ToolRun::Queued | ToolRun::Running { .. } => ToolRun::Running {
        started_at: Some(now),
      },
      ToolRun::Streaming { result, .. } => ToolRun::Streaming {
        started_at: Some(now),
        result,
      },
      ToolRun::Settled {
        ended_at, result, ..
      } => ToolRun::Settled {
        started_at: Some(now),
        ended_at,
        result,
      },
      ToolRun::Aborted {
        ended_at, result, ..
      } => ToolRun::Aborted {
        started_at: Some(now),
        ended_at,
        result,
      },
    };
    self
  }

  #[must_use]
  pub fn apply_result(mut self, result: ToolResultView, partial: bool, now: Instant) -> Self {
    self.run = match (self.run, partial) {
      (ToolRun::Queued, true) => ToolRun::Streaming {
        started_at: None,
        result,
      },
      (ToolRun::Queued, false) => ToolRun::Settled {
        started_at: None,
        ended_at: now,
        result,
      },
      (ToolRun::Running { started_at } | ToolRun::Streaming { started_at, .. }, true) => {
        ToolRun::Streaming { started_at, result }
      }
      (
        ToolRun::Running { started_at }
        | ToolRun::Streaming { started_at, .. }
        | ToolRun::Settled { started_at, .. },
        false,
      ) => ToolRun::Settled {
        started_at,
        ended_at: now,
        result,
      },
      (
        ToolRun::Settled {
          started_at,
          ended_at,
          result: previous,
        },
        true,
      ) => ToolRun::Settled {
        started_at,
        ended_at,
        result: previous,
      },
      (
        ToolRun::Aborted {
          started_at,
          ended_at,
          result: previous,
        },
        true | false,
      ) => ToolRun::Aborted {
        started_at,
        ended_at,
        result: previous,
      },
    };
    self
  }

  #[must_use]
  pub fn abort(mut self, message: &str, now: Instant) -> Self {
    let result = ToolResultView {
      content: vec![serde_json::json!({ "type": "text", "text": message })],
      details: Value::Null,
      is_error: true,
    };
    self.run = match self.run {
      ToolRun::Queued => ToolRun::Aborted {
        started_at: None,
        ended_at: now,
        result,
      },
      ToolRun::Running { started_at }
      | ToolRun::Streaming { started_at, .. }
      | ToolRun::Settled { started_at, .. }
      | ToolRun::Aborted { started_at, .. } => ToolRun::Aborted {
        started_at,
        ended_at: now,
        result,
      },
    };
    self
  }

  #[must_use]
  pub fn result(&self) -> Option<&ToolResultView> {
    match &self.run {
      ToolRun::Queued | ToolRun::Running { .. } => None,
      ToolRun::Streaming { result, .. }
      | ToolRun::Settled { result, .. }
      | ToolRun::Aborted { result, .. } => Some(result),
    }
  }

  pub(crate) fn attachments(&self, show_images: bool) -> impl Iterator<Item = &Value> {
    eligible_image_blocks(self.final_result(), show_images)
  }

  fn final_result(&self) -> Option<&ToolResultView> {
    match &self.run {
      ToolRun::Settled { result, .. } | ToolRun::Aborted { result, .. } => Some(result),
      ToolRun::Queued | ToolRun::Running { .. } | ToolRun::Streaming { .. } => None,
    }
  }

  #[must_use]
  pub fn result_is_partial(&self) -> bool {
    match &self.run {
      ToolRun::Streaming { .. } => true,
      ToolRun::Queued
      | ToolRun::Running { .. }
      | ToolRun::Settled { .. }
      | ToolRun::Aborted { .. } => false,
    }
  }

  #[must_use]
  pub fn started(&self) -> bool {
    match &self.run {
      ToolRun::Queued => false,
      ToolRun::Running { .. } | ToolRun::Settled { .. } | ToolRun::Aborted { .. } => true,
      ToolRun::Streaming { started_at, .. } => started_at.is_some(),
    }
  }

  #[must_use]
  pub fn is_aborted(&self) -> bool {
    match &self.run {
      ToolRun::Aborted { .. } => true,
      ToolRun::Queued
      | ToolRun::Running { .. }
      | ToolRun::Streaming { .. }
      | ToolRun::Settled { .. } => false,
    }
  }

  fn wire_error(&self) -> bool {
    match &self.run {
      ToolRun::Queued | ToolRun::Running { .. } => false,
      ToolRun::Streaming { result, .. }
      | ToolRun::Settled { result, .. }
      | ToolRun::Aborted { result, .. } => result.is_error,
    }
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
        Some("text") => parts.push(crate::transcript::error_summary::normalize_error_details(
          block
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        )),
        Some("image") if !show_images => parts.push(hidden_image_text(block)),
        _ => {}
      }
    }
    parts.join("\n")
  }

  fn display_text(&self, show_images: bool) -> Cow<'_, str> {
    self
      .plain_text(show_images)
      .map_or_else(|| Cow::Owned(self.text_output(show_images)), Cow::Borrowed)
  }

  fn plain_text(&self, show_images: bool) -> Option<&str> {
    let mut plain = None;
    for block in &self.content {
      let text = match block.get("type").and_then(Value::as_str) {
        Some("text") => block
          .get("text")
          .and_then(Value::as_str)
          .unwrap_or_default(),
        Some("image") if !show_images => return None,
        _ => continue,
      };
      if text.contains('\u{1b}') || text.contains('\r') || plain.replace(text).is_some() {
        return None;
      }
    }
    Some(plain.unwrap_or_default().trim_end())
  }
}

pub(super) fn hidden_image_text(block: &Value) -> String {
  let mime = block
    .get("mimeType")
    .and_then(Value::as_str)
    .unwrap_or("image/unknown");
  crate::terminal::terminal_image::image_fallback(mime, None, None)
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
  let keys: &[&str] = match ToolName::from(tool_name) {
    ToolName::Python | ToolName::Ipython | ToolName::WorkerAssign | ToolName::WorkerForward => {
      return details.cloned().unwrap_or(Value::Null);
    }
    ToolName::Bash => bash::DETAIL_KEYS,
    ToolName::Edit => generic::EDIT_DETAIL_KEYS,
    ToolName::Other(_) => return Value::Null,
  };
  if let Some(Value::Object(details)) = details {
    Value::Object(
      keys
        .iter()
        .filter_map(|key| details.get_key_value(*key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect(),
    )
  } else {
    Value::Null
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
  match &card.run {
    ToolRun::Queued => Status::Queued,
    ToolRun::Running { .. } => Status::Running,
    ToolRun::Streaming { started_at, result } => {
      if result.is_error {
        Status::Error
      } else if started_at.is_some() {
        Status::Running
      } else {
        Status::Queued
      }
    }
    ToolRun::Settled { result, .. } | ToolRun::Aborted { result, .. } => {
      if result.is_error {
        Status::Error
      } else {
        Status::Done
      }
    }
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
        " ".repeat(crate::render::rows::Gutter::ToolQuote.mark_col()),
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
  if let Some(dimensions) = dimensions {
    format!(
      "[{mime} - {}x{}]",
      dimensions.width_px, dimensions.height_px
    )
  } else {
    format!("[{mime} - {} omitted]", image_block_size_text(block))
  }
}

pub(crate) fn image_block_dimensions(
  block: &Value,
) -> Option<crate::terminal::terminal_image::ImageDimensions> {
  if let (Some(width), Some(height)) = (
    block.get("widthPx").and_then(Value::as_u64),
    block.get("heightPx").and_then(Value::as_u64),
  ) {
    return Some(crate::terminal::terminal_image::ImageDimensions {
      width_px: width as u32,
      height_px: height as u32,
    });
  }
  if let (Some(data), Some(mime)) = (
    block.get("data").and_then(Value::as_str),
    block.get("mimeType").and_then(Value::as_str),
  ) {
    crate::terminal::terminal_image::get_image_dimensions_prefix(
      data,
      mime,
      crate::terminal::terminal_image::IMAGE_DIMENSIONS_PREFIX_BYTES,
    )
  } else {
    None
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

use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::Future;
use std::sync::Arc;

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine as _;
use eukhe_chord::json::{utf16_len, utf16_prefix, utf16_suffix, JsonValue};
use eukhe_tokens::Tokenizer;
use eukhe_types::pi_ai::{ImageContent, TextContent, UserContentBlock};

use super::types::{
  CodemodeCallStatus, CodemodeEnding, CodemodeError, CodemodeErrorKind, CodemodeNestedCall,
  CodemodeOutputItem, CodemodeResult, TextOrigin,
};
use crate::env::FileError;
use crate::harness::OutputLimits;
use crate::session::SessionError;

/// Lines of the result besides the script's text: the header, markers,
/// notes.
const LINE_MARGIN: i64 = 100;
/// Default token budget for script output.
pub const DEFAULT_MAX_OUTPUT_TOKENS: u64 = 10_000;

/// JS `atob`: the standard alphabet, padding optional, non-zero trailing
/// bits accepted (ASCII whitespace is stripped before decoding).
const ATOB: GeneralPurpose = GeneralPurpose::new(
  &alphabet::STANDARD,
  GeneralPurposeConfig::new()
    .with_decode_allow_trailing_bits(true)
    .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Why a file of the result could not be written; its Display is the
/// reason the tool result shows.
#[derive(Debug, thiserror::Error)]
pub(crate) enum OutputWriteError {
  /// The run has no execution environment to write to.
  #[error("no execution environment")]
  NoEnvironment,
  /// Reading or recording the run's output directory failed.
  #[error("{source}")]
  Directory {
    #[source]
    source: SessionError,
  },
  /// Creating the directory or writing the file failed.
  #[error("{source}")]
  File {
    #[source]
    source: FileError,
  },
}

/// Writes one file of the result under a fixed name (the run's output
/// directory); resolves to its path.
pub(crate) trait OutputFiles: Send + Sync {
  /// Write `data` as `name`.
  fn write(
    &self,
    name: &str,
    data: &[u8],
  ) -> impl Future<Output = Result<String, OutputWriteError>> + Send;
}

/// What [`format_result`] needs besides the result.
pub(crate) struct FormatOptions<'a> {
  /// Images `models.generateImages()` returned during the run.
  pub(crate) generated_images: u64,
  pub(crate) wall_ms: f64,
  pub(crate) max_output_tokens: u64,
  /// The run's tool calls, for the failure summary.
  pub(crate) calls: &'a [CodemodeNestedCall],
  pub(crate) limits: OutputLimits,
  /// The tokenizer of the model that reads the result: it counts the
  /// token budget.
  pub(crate) tokenizer: Arc<Tokenizer>,
}

/// The tool result's content, and the path of the complete text when it was
/// cut.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FormattedResult {
  pub(crate) content: Vec<UserContentBlock>,
  pub(crate) full_output_path: Option<String>,
}

/// An item of the laid-out result.
#[derive(Debug, Clone, PartialEq)]
enum Item {
  Text(String),
  Image { data: String, mime_type: String },
}

/// The range of JS `array.slice(start, end)` on `len` elements.
fn js_slice(len: usize, start: i64, end: Option<i64>) -> std::ops::Range<usize> {
  let len = i64::try_from(len).unwrap_or(i64::MAX);
  let clamp = |index: i64| {
    if index < 0 {
      (len + index).max(0)
    } else {
      index.min(len)
    }
  };
  let start = clamp(start);
  let end = end.map_or(len, clamp).max(start);
  usize::try_from(start).unwrap_or(0)..usize::try_from(end).unwrap_or(0)
}

/// Which end of a text [`within_tokens`] keeps.
#[derive(Debug, Clone, Copy)]
enum End {
  Head,
  Tail,
}

/// The longest start ([`End::Head`]) or end ([`End::Tail`]) of `text`
/// within `budget` tokens of `tokenizer`, cut at a character: the kept
/// length is bisected on the exact count. The probes count through the
/// encoding, outside the tokenizer's cache: each is a different text, never
/// seen again.
fn within_tokens<'t>(text: &'t str, budget: u64, end: End, tokenizer: &Tokenizer) -> &'t str {
  let encoding = tokenizer.encoding();
  if u64::from(encoding.count(text)) <= budget {
    return text;
  }
  let boundaries: Vec<usize> = text
    .char_indices()
    .map(|(index, _)| index)
    .chain([text.len()])
    .collect();
  let chars = boundaries.len() - 1;
  let keep = |kept: usize| match end {
    End::Head => &text[..boundaries[kept]],
    End::Tail => &text[boundaries[chars - kept]..],
  };
  // `keep(low)` fits, `keep(high)` does not.
  let (mut low, mut high) = (0, chars);
  while high - low > 1 {
    let mid = low + (high - low) / 2;
    if u64::from(encoding.count(keep(mid))) <= budget {
      low = mid;
    } else {
      high = mid;
    }
  }
  keep(low)
}

/// JS `x.toFixed(1)`: an exact tie rounds to the larger neighbour, where
/// Rust's formatting rounds it to even.
fn to_fixed_1(x: f64) -> String {
  let scaled = x * 10.0;
  #[expect(
    clippy::float_cmp,
    reason = "detecting an exact binary tie, as JS `toFixed` does"
  )]
  let tie = scaled.fract().abs() == 0.5 && x.mul_add(10.0, -scaled) == 0.0;
  if tie {
    return format!("{:.1}", scaled.ceil() / 10.0);
  }
  format!("{x:.1}")
}

/// Like the script's `text()`: strings as is, other values as compact JSON.
fn value_text(value: &JsonValue) -> String {
  if let JsonValue::String(text) = value {
    text.to_string()
  } else {
    value.to_string()
  }
}

/// Lay out the script's output so the model can tell items apart: with more
/// than one text item, each starts with a `==> text N/M <==` line;
/// `console` lines follow all other output in one `<console_output>` block.
fn format_items(output: &[CodemodeOutputItem], value: Option<&JsonValue>) -> Vec<Item> {
  let returned = value.map(|value| CodemodeOutputItem::Text {
    text: value_text(value),
    origin: TextOrigin::Script,
  });
  let output = output.iter().chain(&returned);
  let total = output
    .clone()
    .filter(|item| {
      matches!(
        item,
        CodemodeOutputItem::Text {
          origin: TextOrigin::Script,
          ..
        }
      )
    })
    .count();
  let mut items = Vec::new();
  let mut console_lines: Vec<&str> = Vec::new();
  let mut index = 0;
  for item in output {
    match item {
      CodemodeOutputItem::Image { data, mime_type } => items.push(Item::Image {
        data: data.clone(),
        mime_type: mime_type.clone(),
      }),
      CodemodeOutputItem::Text {
        text,
        origin: TextOrigin::Console,
      } => console_lines.push(text),
      CodemodeOutputItem::Text {
        text,
        origin: TextOrigin::Script,
      } => {
        index += 1;
        items.push(Item::Text(if total > 1 {
          format!("==> text {index}/{total} <==\n{text}")
        } else {
          text.clone()
        }));
      }
    }
  }
  items.extend((!console_lines.is_empty()).then(|| {
    Item::Text(format!(
      "<console_output>\n{}\n</console_output>",
      console_lines.join("\n")
    ))
  }));
  items
}

/// Join adjacent text items into one, each part starting on its own line
/// (judged by the last non-empty part).
fn join_adjacent_text(items: Vec<Item>) -> Vec<Item> {
  let mut joined = Vec::new();
  let mut text: Option<String> = None;
  let mut last_part_ends_line = true;
  for item in items {
    match item {
      Item::Image { .. } => {
        joined.extend(text.take().map(Item::Text));
        last_part_ends_line = true;
        joined.push(item);
      }
      Item::Text(part) => {
        let buffer = text.get_or_insert_with(String::new);
        if !last_part_ends_line {
          buffer.push('\n');
          last_part_ends_line = true;
        }
        if !part.is_empty() {
          last_part_ends_line = part.ends_with('\n');
        }
        buffer.push_str(&part);
      }
    }
  }
  joined.extend(text.map(Item::Text));
  joined
}

/// Apply the token budget (`max_tokens` of `tokenizer`) and the byte and
/// line limits: when the combined text exceeds one, the text items become
/// one item that keeps the start and end of the text, and images follow
/// it. The complete text is written to `output.txt`.
async fn truncate<W: OutputFiles>(
  items: Vec<Item>,
  max_tokens: u64,
  limits: OutputLimits,
  tokenizer: &Tokenizer,
  files: &W,
) -> (Vec<Item>, Option<String>) {
  let texts: Vec<&str> = items
    .iter()
    .filter_map(|item| match item {
      Item::Text(text) => Some(text.as_str()),
      Item::Image { .. } => None,
    })
    .collect();
  if texts.is_empty() {
    return (items, None);
  }
  let combined = texts.join("\n");
  let length = utf16_len(&combined);
  // Within the byte limit too: a UTF-16 unit is at most 3 UTF-8 bytes,
  // and the rest of the result is a few short lines.
  let max_units = limits.max_bytes as u64 / 4;
  let max_lines = i64::try_from(limits.max_lines).unwrap_or(i64::MAX);
  let line_budget = (max_lines - LINE_MARGIN).div_euclid(2);
  let line_count = i64::try_from(combined.split('\n').count()).unwrap_or(i64::MAX);
  if (length as u64) <= max_units
    && line_count <= 2 * line_budget
    && tokenizer.check_token_budget(&[&combined], max_tokens).fits
  {
    return (items, None);
  }
  let head_tokens = max_tokens / 2;
  let tail_tokens = max_tokens - head_tokens;
  let head_units = max_units / 2;
  let tail_units = max_units - head_units;
  let head_lines: Vec<&str> = within_tokens(
    utf16_prefix(&combined, usize::try_from(head_units).unwrap_or(usize::MAX)),
    head_tokens,
    End::Head,
    tokenizer,
  )
  .split('\n')
  .collect();
  let head = head_lines[js_slice(head_lines.len(), 0, Some(line_budget))].join("\n");
  let tail = if tail_tokens > 0 {
    let tail_lines: Vec<&str> = within_tokens(
      utf16_suffix(&combined, usize::try_from(tail_units).unwrap_or(usize::MAX)),
      tail_tokens,
      End::Tail,
      tokenizer,
    )
    .split('\n')
    .collect();
    tail_lines[js_slice(tail_lines.len(), -line_budget, None)].join("\n")
  } else {
    String::new()
  };
  let original_tokens = tokenizer.count_text(&combined);
  let removed = combined
    .get(head.len()..combined.len().saturating_sub(tail.len()))
    .map_or(0, |middle| tokenizer.count_text(middle));
  let mut text = format!(
        "Warning: truncated output (original token count: {original_tokens})\nTotal output lines: {line_count}\n\n{head}…{removed} tokens truncated…{tail}"
    );
  let spilled = files.write("output.txt", combined.as_bytes()).await;
  let full_output_path = match spilled {
    Ok(path) => {
      let _ = write!(text, "\n\n[Full output: {path} (read with offset/limit)]");
      Some(path)
    }
    Err(error) => {
      let _ = write!(text, "\n\n[Could not save the full output: {error}]");
      None
    }
  };
  let mut truncated = vec![Item::Text(text)];
  truncated.extend(
    items
      .into_iter()
      .filter(|item| matches!(item, Item::Image { .. })),
  );
  (truncated, full_output_path)
}

/// File extension of an image type `image()` accepts.
fn image_extension(mime_type: &str) -> &'static str {
  const EXTENSIONS: [(&str, &str); 4] = [
    ("image/png", ".png"),
    ("image/jpeg", ".jpg"),
    ("image/gif", ".gif"),
    ("image/webp", ".webp"),
  ];
  EXTENSIONS
    .iter()
    .find_map(|(mime, extension)| (*mime == mime_type).then_some(*extension))
    .unwrap_or(".bin")
}

/// Save one image as `image-<index><ext>`; the label names its path, or why
/// it was not saved. A failed write must not discard the result of a script
/// whose calls already ran: it becomes part of the label.
async fn label_image<W: OutputFiles>(
  data: &str,
  mime_type: &str,
  index: usize,
  files: &W,
) -> String {
  let cleaned: String = data
    .chars()
    .filter(|c| !matches!(c, '\t' | '\n' | '\u{c}' | '\r' | ' '))
    .collect();
  // JS `atob` throws on invalid base64 and fails the whole layout; here the
  // label says so instead.
  let bytes = match ATOB.decode(cleaned) {
    Ok(bytes) => bytes,
    Err(error) => {
      return format!("[Image ({mime_type}) could not be saved: invalid base64: {error}]")
    }
  };
  let kind = format!("{mime_type}, {} bytes", bytes.len());
  let name = format!("image-{index}{}", image_extension(mime_type));
  files.write(&name, &bytes).await.map_or_else(
    |error| format!("[Image ({kind}) could not be saved: {error}]"),
    |path| format!("[Image saved to {path} ({kind})]"),
  )
}

/// Save each image to a file and put a text item with its path before it;
/// an image shown twice is saved once.
async fn save_images<W: OutputFiles>(items: Vec<Item>, files: &W) -> Vec<Item> {
  let mut labels: HashMap<String, String> = HashMap::new();
  let mut result = Vec::with_capacity(items.len());
  for item in items {
    match item {
      Item::Text(_) => result.push(item),
      Item::Image {
        ref data,
        ref mime_type,
      } => {
        let label = if let Some(label) = labels.get(data) {
          label.clone()
        } else {
          let label = label_image(data, mime_type, labels.len() + 1, files).await;
          labels.insert(data.clone(), label.clone());
          label
        };
        result.push(Item::Text(label));
        result.push(item);
      }
    }
  }
  result
}

fn status_text(status: CodemodeCallStatus) -> &'static str {
  const STATUS_TEXT: [&str; 4] = ["running", "ok", "error", "cancelled"];
  STATUS_TEXT[status as usize]
}

fn format_error(error: &CodemodeError, calls: &[CodemodeNestedCall]) -> String {
  let head = if error.kind == CodemodeErrorKind::Script {
    error.stack.clone().unwrap_or_else(|| {
      format!(
        "{}: {}",
        error.name.as_deref().unwrap_or("Error"),
        error.message
      )
    })
  } else {
    const PREFIXES: [&str; 4] = [
      "",
      "Script timed out: ",
      "Script aborted: ",
      "Script sandbox failed: ",
    ];
    format!("{}{}", PREFIXES[error.kind as usize], error.message)
  };
  let summary = if calls.is_empty() {
    "No tool calls were made.".to_owned()
  } else {
    let list: Vec<String> = calls
      .iter()
      .map(|call| format!("{} ({})", call.name, status_text(call.status)))
      .collect();
    format!(
      "Tool calls made before the failure (they are not undone): {}",
      list.join(", ")
    )
  };
  format!("{head}\n\n{summary}")
}

/// The tool result's content for a script's result, and the path of the
/// complete text when it was cut.
pub(crate) async fn format_result<W: OutputFiles>(
  result: &CodemodeResult,
  options: FormatOptions<'_>,
  files: &W,
) -> FormattedResult {
  let (mut items, status) = match &result.ending {
    CodemodeEnding::Completed { value, .. } => (
      format_items(&result.output, value.as_ref()),
      "Script completed",
    ),
    CodemodeEnding::Failed(error) => {
      let mut items = format_items(&result.output, None);
      items.push(Item::Text(format!(
        "Script error:\n{}",
        format_error(error, options.calls)
      )));
      (items, "Script failed")
    }
  };
  let generated = options.generated_images;
  if generated > 0 && !items.iter().any(|item| matches!(item, Item::Image { .. })) {
    let plural = if generated == 1 { "" } else { "s" };
    items.push(Item::Text(format!(
            "Note: models.generateImages() returned {generated} image{plural} that the script did not show. Show each image block of result.output with image(block)."
        )));
  }
  let (truncated, full_output_path) = truncate(
    join_adjacent_text(items),
    options.max_output_tokens,
    options.limits,
    &options.tokenizer,
    files,
  )
  .await;
  // After truncation, which joins the text items and moves images after
  // them, so each path stays next to its image.
  let content = join_adjacent_text(save_images(truncated, files).await);
  let header = format!(
    "{status}\nWall time {} seconds\nOutput:\n",
    to_fixed_1(options.wall_ms / 1000.0)
  );
  let mut blocks = vec![UserContentBlock::Text(TextContent::new(header))];
  blocks.extend(content.into_iter().map(|item| match item {
    Item::Text(text) => UserContentBlock::Text(TextContent::new(text)),
    Item::Image { data, mime_type } => UserContentBlock::Image(ImageContent { data, mime_type }),
  }));
  FormattedResult {
    content: blocks,
    full_output_path,
  }
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;

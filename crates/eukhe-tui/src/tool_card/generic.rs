use serde_json::Value;

use super::diff::EditDiff;
use super::layout::NativeBody;
use super::summary::{duration, first_line, line_count, string_arg, SummaryRow};
use super::{format_size, panel_status, ToolCallCard};
use crate::chat::Detail;
use crate::element::{self, Tick};
use crate::theme::{Theme, ThemeColor};
use crate::Line;

/// The result details an edit card reads: the per-file diffs.
pub(super) const EDIT_DETAIL_KEYS: &[&str] = &["files"];

#[must_use]
pub fn render(
  card: &ToolCallCard,
  frame: usize,
  detail: Detail,
  theme: &Theme,
  width: usize,
  show_images: bool,
) -> Vec<Line> {
  let diff = card
    .final_result()
    .filter(|result| card.name == crate::tool_card::ToolName::Edit && !result.is_error)
    .and_then(|result| EditDiff::from_details(&result.details));
  let output;
  let (body, summary) = if let Some(diff) = diff {
    let summary = summary_row(card, "", Some(&diff));
    (NativeBody::Diff(diff), summary)
  } else {
    output = card
      .result
      .as_ref()
      .map_or_default(|result| result.text_output(show_images));
    let text = output.trim();
    (NativeBody::Text(text), summary_row(card, text, None))
  };
  let column = body.column(card, summary, detail, theme, width, show_images);
  element::render(&column, theme, width, Tick(frame))
}

/// The one-row summary (the whole card at the default detail). An edit
/// with a diff counts its rows; one without counts its patch's.
fn summary_row<'a>(
  card: &'a ToolCallCard,
  output: &str,
  diff: Option<&EditDiff<'_>>,
) -> SummaryRow<'a> {
  let (mut argument, mut results) = call_summary(card.name.as_str(), &card.args, diff);
  if card.name.as_str() == "zoom"
    && card.args["id"].is_u64()
    && !output.is_empty()
    && card.result.as_ref().is_some_and(|result| !result.is_error)
  {
    let line = first_line(output);
    let cue = line
      .strip_prefix(&argument)
      .and_then(|s| s.strip_prefix('|'))
      .unwrap_or(line);
    argument.push(' ');
    argument.push_str(&crate::memory_block::one_line(
      &cue[..cue.floor_char_boundary(160)],
    ));
  }
  if card.name != crate::tool_card::ToolName::Edit {
    results.extend(line_count(output).map(|count| (count, ThemeColor::Dim)));
  }
  SummaryRow {
    status: panel_status(card),
    name: card.name.as_str(),
    argument,
    results,
    duration: duration(card),
    error: None,
  }
}

/// The argument summary and the argument-derived result parts of one call:
/// `read` its path (selector included); `edit` the patched path(s) and the
/// `+N -M` row counts; `write` its path and the content's size; `grep` the
/// pattern and the path; `glob` the path; any other tool its first string
/// argument, else its `i` intent.
fn call_summary(
  name: &str,
  args: &Value,
  diff: Option<&EditDiff<'_>>,
) -> (String, Vec<(String, ThemeColor)>) {
  let path = string_arg(args, "path").unwrap_or_default();
  match name {
    "read" | "glob" => (path.to_string(), Vec::new()),
    "zoom" if args["id"].is_u64() && args["n"].is_u64() => {
      (format!("{}+{}", args["id"], args["n"]), Vec::new())
    }
    "date" if args["id"].is_u64() => (args["id"].to_string(), Vec::new()),
    "edit" => edit_summary(string_arg(args, "input").unwrap_or_default(), diff),
    "write" => {
      let content = string_arg(args, "content").unwrap_or_default();
      let mut results = Vec::new();
      if let Some(count) = line_count(content) {
        results.push((
          format!("{count} ({})", format_size(content.len())),
          ThemeColor::Dim,
        ));
      }
      (path.to_string(), results)
    }
    "grep" => {
      let pattern = string_arg(args, "pattern").unwrap_or_default();
      let argument = if path.is_empty() {
        pattern.to_string()
      } else {
        format!("{pattern} in {path}")
      };
      (argument, Vec::new())
    }
    _ => {
      let first_string = args.as_object().and_then(|object| {
        object
          .iter()
          .filter(|(key, _)| key.as_str() != "i")
          .find_map(|(_, value)| value.as_str())
      });
      let argument = first_string
        .or_else(|| string_arg(args, "i"))
        .map_or_default(first_line);
      (argument.to_string(), Vec::new())
    }
  }
}

/// A hashline patch's summary: the distinct `[PATH#TAG]` headers' paths
/// (` ; `-joined), and `+N` added rows (the `+` body lines) with `-M`
/// removed rows (the `CUT N.=M` / `PUT N.=M:` ranges; `-M` only when any).
fn edit_summary(input: &str, diff: Option<&EditDiff<'_>>) -> (String, Vec<(String, ThemeColor)>) {
  let mut paths: Vec<&str> = Vec::new();
  let mut added = 0usize;
  let mut removed = 0usize;
  for line in input.lines() {
    if let Some(path) = patch_header_path(line) {
      if !paths.contains(&path) {
        paths.push(path);
      }
    } else if line.starts_with('+') {
      added += 1;
    } else if let Some(count) = replaced_range_rows(line) {
      removed += count;
    }
  }
  let (added, removed) = diff.map_or((added, removed), EditDiff::counts);
  (
    paths.join(" ; "),
    vec![(row_counts(added, removed), ThemeColor::Dim)],
  )
}

/// `+N -M` (`-M` only when any).
fn row_counts(added: usize, removed: usize) -> String {
  if removed > 0 {
    format!("+{added} -{removed}")
  } else {
    format!("+{added}")
  }
}

/// The path of a `[PATH#TAG]` patch header line.
fn patch_header_path(line: &str) -> Option<&str> {
  let inner = line.strip_prefix('[')?.strip_suffix(']')?;
  let (path, _tag) = inner.rsplit_once('#')?;
  (!path.is_empty()).then_some(path)
}

/// The rows a `CUT N.=M` / `CUT N` / `PUT N.=M:` op removes.
fn replaced_range_rows(line: &str) -> Option<usize> {
  let rest = line
    .strip_prefix("CUT ")
    .or_else(|| line.strip_prefix("PUT "))?;
  let spec = rest.split_whitespace().next()?.trim_end_matches(':');
  let (from, to) = if let Some((from, to)) = spec.split_once(".=") {
    (from.parse::<usize>().ok()?, to.parse::<usize>().ok()?)
  } else {
    if line.starts_with("PUT ") {
      return None;
    }
    let at = spec.parse::<usize>().ok()?;
    (at, at)
  };
  Some(to.checked_sub(from)? + 1)
}

#[cfg(test)]
#[path = "generic_tests.rs"]
mod tests;

// Line numbers are `u32` like omp's; a text with more than `u32::MAX` lines
// cannot be held in memory.
#![allow(clippy::cast_possible_truncation)]

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::diff::{line_runs, Kind, Run};

const DIFF_CONTEXT_LINES: usize = 2;
const ADDED_RUN_CONTEXT_LINES: usize = 2;
const PREVIEW_ELISION_MARKER: &str = "…";
const PREVIEW_GAP_ROW: &str = "";
const OPENERS: [(char, char); 3] = [(')', '('), (']', '['), ('}', '{')];

/// Rendered diff plus the 1-indexed first changed line in the new text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DiffOutput {
  /// Numbered diff rows.
  pub(crate) diff: String,
  /// First line affected in the new text.
  pub(crate) first_changed_line: Option<u32>,
}

/// Lines of a text visible before adding enclosing bracket context. A common
/// run adjoins a change at each end except at the file boundaries.
fn visible_lines(runs: &[Run], span: impl Fn(&Run) -> &std::ops::Range<usize>) -> BTreeSet<usize> {
  let mut visible = BTreeSet::new();
  for (index, run) in runs.iter().enumerate() {
    let lines = span(run);
    if run.kind != Kind::Context {
      visible.extend(lines.clone());
      continue;
    }
    if index > 0 {
      visible.extend(lines.clone().take(DIFF_CONTEXT_LINES));
    }
    if index + 1 < runs.len() {
      visible.extend(lines.clone().rev().take(DIFF_CONTEXT_LINES));
    }
  }
  visible
}

/// Generate a numbered diff with nearby and enclosing-block context.
pub(crate) fn generate_diff_string(old: &str, new: &str) -> DiffOutput {
  let runs = line_runs(old, new);
  let old_lines: Vec<_> = old.split('\n').collect();
  let new_lines: Vec<_> = new.split('\n').collect();
  let old_visible = visible_lines(&runs, |run| &run.old);
  let new_visible = visible_lines(&runs, |run| &run.new);
  let old_brackets = find_block_context_lines(&old_lines, &old_visible);
  let new_brackets = find_block_context_lines(&new_lines, &new_visible);
  let mut diff = String::new();
  let mut first_changed_line = None;
  for run in runs {
    if run.kind == Kind::Context {
      let mut previous = None;
      for (from, to) in run.old.zip(run.new) {
        let extra = !old_visible.contains(&from);
        if extra && !old_brackets.contains(&from) && !new_brackets.contains(&to) {
          continue;
        }
        if previous.is_some_and(|(line, was_extra)| from > line + 1 && (extra || was_extra)) {
          diff.push('\n');
        }
        previous = Some((from, extra));
        writeln!(diff, " {}|{}", from + 1, old_lines[from]).expect("writing a string");
      }
    } else {
      first_changed_line.get_or_insert(run.new.start as u32 + 1);
      let (prefix, span, lines) = if run.kind == Kind::Added {
        ('+', run.new, &new_lines)
      } else {
        ('-', run.old, &old_lines)
      };
      for index in span {
        writeln!(diff, "{prefix}{}|{}", index + 1, lines[index]).expect("writing a string");
      }
    }
  }
  diff.pop();
  DiffOutput {
    diff,
    first_changed_line,
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScannerMode {
  Code,
  Quoted(char),
  BlockComment,
}

#[derive(Debug)]
struct StackEntry {
  opener: char,
  line_number: usize,
  visible: bool,
}

fn is_hash_comment_start(line: &str, byte_index: usize) -> bool {
  line.as_bytes()[..byte_index]
    .iter()
    .all(|byte| matches!(byte, b' ' | b'\t'))
}

/// Off-window lines holding the bracket that opens or closes a visible one.
///
/// omp asks tree-sitter first and falls back to this lexical scan for files
/// without a grammar; eukhe has no grammars yet, so the scan is the whole
/// behavior.
fn find_block_context_lines(full_lines: &[&str], visible: &BTreeSet<usize>) -> BTreeSet<usize> {
  let mut context = BTreeSet::new();
  if visible.is_empty() || visible.len() >= full_lines.len() {
    return context;
  }
  let mut stack: Vec<StackEntry> = Vec::new();
  let mut mode = ScannerMode::Code;
  let mut escaped = false;

  for (line_number, &line) in full_lines.iter().enumerate() {
    let line_visible = visible.contains(&line_number);
    let mut chars = line.char_indices().peekable();
    while let Some((byte_index, character)) = chars.next() {
      let next = chars.peek().map(|(_, value)| *value);
      if mode == ScannerMode::BlockComment {
        if character == '*' && next == Some('/') {
          mode = ScannerMode::Code;
          chars.next();
        }
        continue;
      }
      if let ScannerMode::Quoted(quote) = mode {
        if escaped {
          escaped = false;
          continue;
        }
        if character == '\\' {
          escaped = true;
          continue;
        }
        if character == quote {
          mode = ScannerMode::Code;
        }
        continue;
      }
      if character == '/' && next == Some('/') {
        break;
      }
      if character == '/' && next == Some('*') {
        mode = ScannerMode::BlockComment;
        chars.next();
        continue;
      }
      if character == '#' && is_hash_comment_start(line, byte_index) {
        break;
      }
      if matches!(character, '\'' | '"' | '`') {
        mode = ScannerMode::Quoted(character);
        continue;
      }
      if matches!(character, '(' | '[' | '{') {
        stack.push(StackEntry {
          opener: character,
          line_number,
          visible: line_visible,
        });
        continue;
      }
      let opener = OPENERS
        .iter()
        .find_map(|&(close, open)| (character == close).then_some(open));
      let matched_index =
        opener.and_then(|opener| stack.iter().rposition(|entry| entry.opener == opener));
      if let Some(match_index) = matched_index {
        let matched = stack.remove(match_index);
        stack.truncate(match_index);
        if line_visible && !matched.visible {
          context.insert(matched.line_number);
        }
        if matched.visible && !line_visible {
          context.insert(line_number);
        }
      }
    }
    if matches!(mode, ScannerMode::Quoted('\'' | '"')) {
      mode = ScannerMode::Code;
      escaped = false;
    }
  }
  context
}

fn is_preview_separator(line: &str) -> bool {
  line == PREVIEW_ELISION_MARKER || line == PREVIEW_GAP_ROW
}

fn append_preview_line<'a>(output: &mut Vec<Cow<'a, str>>, line: Cow<'a, str>) {
  let normalized = if matches!(&*line, "..." | PREVIEW_ELISION_MARKER | "+…") {
    Cow::Borrowed(PREVIEW_ELISION_MARKER)
  } else {
    line
  };
  if is_preview_separator(&normalized)
    && output.last().is_none_or(|last| is_preview_separator(last))
  {
    return;
  }
  output.push(normalized);
}

#[derive(Debug)]
struct ParsedCompactDiffLine<'a> {
  kind: Kind,
  line_number: i64,
  content: &'a str,
}

fn parse_integer_prefix(value: &str) -> Option<i64> {
  let value = value.trim_start();
  let (negative, digits) = if let Some(rest) = value.strip_prefix('-') {
    (true, rest)
  } else if let Some(rest) = value.strip_prefix('+') {
    (false, rest)
  } else {
    (false, value)
  };
  let digit_count = digits.bytes().take_while(u8::is_ascii_digit).count();
  let magnitude = digits[..digit_count].parse::<i64>().ok()?;
  if negative {
    magnitude.checked_neg()
  } else {
    Some(magnitude)
  }
}

fn parse_compact_diff_line(line: &str) -> Option<ParsedCompactDiffLine<'_>> {
  let (kind, body) = match line.as_bytes().first().copied()? {
    b'+' => (Kind::Added, &line[1..]),
    b'-' => (Kind::Removed, &line[1..]),
    b' ' => (Kind::Context, &line[1..]),
    _ => return None,
  };
  let separator = body.find('|')?;
  let line_number = parse_integer_prefix(&body[..separator])?;
  Some(ParsedCompactDiffLine {
    kind,
    line_number,
    content: &body[separator + 1..],
  })
}

/// Move the added `run` into `output`, its middle elided when long.
fn append_added_run(output: &mut Vec<Cow<'_, str>>, run: &mut Vec<String>, edge_lines: usize) {
  let collapse_threshold = edge_lines * 2 + 1;
  if run.len() <= collapse_threshold {
    for line in run.drain(..) {
      append_preview_line(output, Cow::Owned(line));
    }
    return;
  }
  let tail_start = run.len() - edge_lines;
  for (index, line) in run.drain(..).enumerate() {
    if index == edge_lines {
      append_preview_line(output, Cow::Borrowed(PREVIEW_ELISION_MARKER));
    }
    if index < edge_lines || index >= tail_start {
      append_preview_line(output, Cow::Owned(line));
    }
  }
}

/// Build a compact current-file preview from numbered diff rows.
pub(crate) fn build_compact_diff_preview(diff: &str) -> String {
  let lines = diff.split('\n').filter(|_| !diff.is_empty());
  let added_run_context = ADDED_RUN_CONTEXT_LINES;
  let mut added_lines = 0_usize;
  let mut removed_lines = 0_usize;
  let mut formatted = Vec::new();
  let mut added_run = Vec::new();

  for line in lines {
    let Some(parsed) = parse_compact_diff_line(line) else {
      append_added_run(&mut formatted, &mut added_run, added_run_context);
      append_preview_line(&mut formatted, Cow::Borrowed(line));
      continue;
    };
    match parsed.kind {
      Kind::Added => {
        added_lines += 1;
        added_run.push(format!("{}:{}", parsed.line_number, parsed.content));
      }
      Kind::Removed => {
        append_added_run(&mut formatted, &mut added_run, added_run_context);
        removed_lines += 1;
      }
      Kind::Context => {
        append_added_run(&mut formatted, &mut added_run, added_run_context);
        let new_line_number = parsed.line_number + i64::try_from(added_lines).unwrap_or(i64::MAX)
          - i64::try_from(removed_lines).unwrap_or(i64::MAX);
        append_preview_line(
          &mut formatted,
          Cow::Owned(format!("{new_line_number}:{}", parsed.content)),
        );
      }
    }
  }
  append_added_run(&mut formatted, &mut added_run, added_run_context);
  while formatted
    .last()
    .is_some_and(|line| is_preview_separator(line))
  {
    formatted.pop();
  }
  formatted.join("\n")
}

#[cfg(test)]
#[path = "diff_string_tests.rs"]
mod tests;

//! Model-facing numbered diff and its compact preview (port of omp
//! `crates/edit/src/diff_string.rs`).
//!
//! `generate_diff_string` renders `+N|new`, `-N|old`, and ` N|context` rows
//! with two lines of context and the off-window lines of brackets the visible
//! rows open or close. `build_compact_diff_preview` turns those rows into the
//! `N:TEXT` preview of the edited file shown in edit results.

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
            // Every changed line was visible already. A bracket outside the
            // window therefore belongs to a common run, in both coordinate
            // systems. Only gaps next to those extra rows get a blank row.
            let mut previous = None;
            for (from, to) in run.old.zip(run.new) {
                let extra = !old_visible.contains(&from);
                if extra && !old_brackets.contains(&from) && !new_brackets.contains(&to) {
                    continue;
                }
                if previous.is_some_and(|(line, was_extra)| from > line + 1 && (extra || was_extra))
                {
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
            let opener = match character {
                ')' => Some('('),
                ']' => Some('['),
                '}' => Some('{'),
                _ => None,
            };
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
    if digit_count == 0 {
        return None;
    }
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
                let new_line_number = parsed.line_number
                    + i64::try_from(added_lines).unwrap_or(i64::MAX)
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
mod tests {
    use super::*;

    fn rows(old: &[&str], new: &[&str]) -> Vec<String> {
        generate_diff_string(&old.join("\n"), &new.join("\n"))
            .diff
            .split('\n')
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn collapses_unchanged_lines_between_distant_edits() {
        let old_lines = (1..=20)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>();
        let mut new_lines = old_lines.clone();
        new_lines[1] = "line 2 changed".to_owned();
        new_lines[17] = "line 18 changed".to_owned();
        let old: Vec<&str> = old_lines.iter().map(String::as_str).collect();
        let new: Vec<&str> = new_lines.iter().map(String::as_str).collect();
        let result = generate_diff_string(&old.join("\n"), &new.join("\n"));
        assert_eq!(
            result.diff,
            " 1|line 1\n-2|line 2\n+2|line 2 changed\n 3|line 3\n 4|line 4\n 16|line 16\n \
             17|line 17\n-18|line 18\n+18|line 18 changed\n 19|line 19\n 20|line 20"
        );
        assert_eq!(result.first_changed_line, Some(2));
    }

    #[test]
    fn adds_matching_bracket_line_beyond_context() {
        let old = [
            "function outer() {",
            "  const value = 1;",
            "  const two = 2;",
            "  const three = 3;",
            "  const four = 4;",
            "  return value + two + three + four;",
            "}",
        ];
        let mut new = old;
        new[0] = "function renamed() {";
        assert_eq!(
            rows(&old, &new),
            [
                "-1|function outer() {",
                "+1|function renamed() {",
                " 2|  const value = 1;",
                " 3|  const two = 2;",
                "",
                " 7|}",
            ]
        );
    }

    #[test]
    fn translates_new_block_context_to_old_line_numbers() {
        let old = [
            "function outer() {",
            "  const a = 1;",
            "  const keep = 2;",
            "  const b = 3;",
            "  const c = 4;",
            "  const d = 5;",
            "  return a + keep + b;",
            "}",
            "tail();",
        ];
        let mut new = old;
        new[1] = "  const a = 10;";
        let lines = rows(&old, &new);
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.ends_with("|}"))
                .collect::<Vec<_>>(),
            [" 8|}"]
        );
        assert!(lines.contains(&" 1|function outer() {".to_owned()));
    }

    #[test]
    fn compact_preview_matches_omp_diff_preview_cases() {
        let cases = [
            (
                " 1|alpha\n-2|beta\n+2|DELTA\n+3|EPSILON\n 3|gamma",
                "1:alpha\n2:DELTA\n3:EPSILON\n4:gamma",
            ),
            (
                " 1|a1\n 2|a2\n-3|a3\n-4|a4\n+3|X\n+4|Y\n+5|Z\n 5|a5\n 6|a6\n 7|a7",
                "1:a1\n2:a2\n3:X\n4:Y\n5:Z\n6:a5\n7:a6\n8:a7",
            ),
            (
                "+10|line 1\n+11|line 2\n+12|line 3\n+13|line 4\n+14|line 5\n+15|line 6\n+16|line 7",
                "10:line 1\n11:line 2\n…\n15:line 6\n16:line 7",
            ),
            (" 1|alpha\n...\n...\n…\n 20|omega", "1:alpha\n…\n20:omega"),
            (
                "\n 1|alpha\n\n-5|beta\n\n 9|gamma\n\n-12|omitted",
                "1:alpha\n\n8:gamma",
            ),
        ];
        for (diff, preview) in cases {
            assert_eq!(build_compact_diff_preview(diff), preview, "{diff:?}");
        }
    }
}

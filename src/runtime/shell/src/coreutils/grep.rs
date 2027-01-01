use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::Write as _;
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::Path;

use grep_regex::RegexMatcherBuilder;
use grep_searcher::sinks::Bytes;
use grep_searcher::SearcherBuilder;
use walkdir::WalkDir;

use super::{broken, message, operands_or, options, reason, Io, Options, Syntax};

const LINE_BUFFER_LIMIT: usize = 16 * 1024 * 1024;

fn basic(pattern: &str) -> String {
  const OPERATORS: &str = "(){}|+?";
  let mut out = String::with_capacity(pattern.len());
  let mut chars = pattern.chars();
  let mut start = true;
  while let Some(c) = chars.next() {
    match c {
      '\\' => match chars.next().unwrap_or('\\') {
        op if OPERATORS.contains(op) => out.push(op),
        '<' | '>' => out.push_str("\\b"),
        other => {
          out.push('\\');
          out.push(other);
        }
      },
      c if OPERATORS.contains(c) || (start && c == '*') => {
        out.push('\\');
        out.push(c);
      }
      c => out.push(c),
    }
    start = c == '^' && out.len() == 1;
  }
  out
}

enum Input<'a> {
  Stdin,
  File(&'a Path),
  Error(&'a std::io::Error),
  Loop,
}

fn shown<'a>(path: &'a Path, cwd: &Path, dotted: bool) -> Cow<'a, str> {
  match path.strip_prefix(cwd) {
    Ok(relative) if dotted => Cow::Owned(format!("./{}", relative.display())),
    Ok(relative) => relative.to_string_lossy(),
    Err(_) => path.to_string_lossy(),
  }
}

fn walk(
  operands: &[&str],
  cwd: &Path,
  recursion: Option<char>,
  cancelled: &dyn Fn() -> bool,
  mut visit: impl FnMut(&str, Input<'_>) -> ControlFlow<i32>,
) -> ControlFlow<i32> {
  for &operand in operands {
    if cancelled() {
      return Break(130);
    }
    if operand == "-" {
      visit("(standard input)", Input::Stdin)?;
      continue;
    }
    let path = cwd.join(operand);
    if !path.is_dir() {
      visit(operand, Input::File(&path))?;
      continue;
    }
    let Some(mode) = recursion else {
      visit(
        operand,
        Input::Error(&std::io::ErrorKind::IsADirectory.into()),
      )?;
      continue;
    };
    let dotted = operand == "." || operand.starts_with("./");
    let entries = WalkDir::new(&path)
      .follow_links(mode == 'R')
      .sort_by_file_name();
    for entry in entries {
      if cancelled() {
        return Break(130);
      }
      match entry {
        Ok(file) if file.file_type().is_file() => {
          visit(&shown(file.path(), cwd, dotted), Input::File(file.path()))?;
        }
        Ok(_) => {}
        Err(error) => {
          let name = shown(error.path().unwrap_or(&path), cwd, dotted);
          visit(&name, error.io_error().map_or(Input::Loop, Input::Error))?;
        }
      }
    }
  }
  Continue(())
}

#[allow(clippy::too_many_lines)] // Option parsing, matching and the output modes of one command.
pub(super) fn grep(args: &[String], cwd: &Path, io: &mut Io) -> Option<i32> {
  let Options {
    set,
    mut patterns,
    operands,
  } = options(args, Syntax::Grep)?;
  let mut operands = operands.as_slice();
  if patterns.is_empty() {
    let (first, rest) = operands.split_first()?;
    patterns.push(*first);
    operands = rest;
  }
  let Io {
    stdin,
    stdout,
    stderr,
    cancelled,
  } = io;
  let has = |flag: char| set.contains(flag);
  let recursion = set.chars().rfind(|flag| matches!(flag, 'r' | 'R'));
  let recursive = recursion.is_some();
  let pattern = if set.contains(['F', 'E']) {
    patterns.join("\n")
  } else {
    patterns
      .iter()
      .map(|p| basic(p))
      .collect::<Vec<_>>()
      .join("\n")
  };
  let matcher = match RegexMatcherBuilder::new()
    .case_insensitive(has('i'))
    .word(has('w'))
    .whole_line(has('x'))
    .fixed_strings(has('F'))
    .build(&pattern)
  {
    Ok(matcher) => matcher,
    Err(error) => {
      message(*stderr, "grep", &error.to_string());
      return Some(2);
    }
  };
  let mut searcher = SearcherBuilder::new()
    .heap_limit(Some(LINE_BUFFER_LIMIT))
    .line_number(true)
    .invert_match(has('v'))
    .build();
  let operands = operands_or(operands, if recursive { &["."] } else { &["-"] });
  let mut failed = false;
  let fail = |name: &str, error: &std::io::Error, stderr: &mut dyn std::io::Write| {
    if !has('s') {
      message(stderr, "grep", &format!("{name}: {}", reason(error)));
    }
  };
  let quiet = has('q');
  let stop_at_first = quiet || has('l');
  let counts = has('c');
  let show_lines = !stop_at_first && !counts;
  let named = !stop_at_first && (has('H') || (!has('h') && (operands.len() > 1 || recursive)));
  let numbers = has('n');
  let mut found = false;
  let mut text = String::new();
  let result = walk(operands, cwd, recursion, *cancelled, |name, input| {
    let path = match input {
      Input::Stdin => None,
      Input::File(path) => Some(path),
      Input::Error(error) => {
        failed = true;
        fail(name, error, *stderr);
        return Continue(());
      }
      Input::Loop => {
        if !has('s') {
          message(
            *stderr,
            "grep",
            &format!("{name}: warning: recursive directory loop"),
          );
        }
        return Continue(());
      }
    };
    text.clear();
    if named {
      text.push_str(name);
      text.push(':');
    }
    let prefix = text.len();
    let mut count = 0u64;
    let mut unwritten: Option<std::io::Error> = None;
    let sink = Bytes(|number, line| {
      count += 1;
      if show_lines {
        text.truncate(prefix);
        if numbers {
          let _ = write!(text, "{number}:");
        }
        let line =
          std::str::from_utf8(line).map_or_else(|_| String::from_utf8_lossy(line), Cow::Borrowed);
        text.push_str(&line);
        if !line.ends_with('\n') {
          text.push('\n');
        }
        if let Err(error) = stdout.write_all(text.as_bytes()) {
          let kind = error.kind();
          unwritten = Some(error);
          return Err(kind.into());
        }
      }
      Ok(!stop_at_first)
    });
    let outcome = if let Some(path) = path {
      searcher.search_path(&matcher, path, sink)
    } else {
      searcher.search_reader(&matcher, &mut **stdin, sink)
    };
    if let Some(error) = unwritten {
      return Break(broken("grep", &error, *stderr));
    }
    if let Err(error) = outcome {
      failed = true;
      fail(name, &error, *stderr);
      return Continue(());
    }
    let has_match = count > 0;
    found |= has_match;
    if stop_at_first {
      if !has_match {
        return Continue(());
      }
      if quiet {
        return Break(0);
      }
      text.push_str(name);
    } else if counts {
      let _ = write!(text, "{count}");
    } else {
      return Continue(());
    }
    text.push('\n');
    if let Err(error) = stdout.write_all(text.as_bytes()) {
      return Break(broken("grep", &error, *stderr));
    }
    Continue(())
  });
  Some(match result {
    Break(status) => status,
    Continue(()) if failed => 2,
    Continue(()) => i32::from(!found),
  })
}

#[cfg(test)]
#[path = "grep_tests.rs"]
mod tests;

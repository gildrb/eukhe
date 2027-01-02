use super::bash::{descriptor, js_trim, js_trim_end, path_tail, preview_bash_command, CodePreview};
use super::cell::parse_ipython_bash_cell;
use super::shapes::PreviewShape;
use crate::render::text_shapes::{first_of, TextShape};

fn python_file_operation(line: &str, previous: &[String]) -> Option<String> {
  let operation = PreviewShape::FileOp.captures(line)?;
  let name = operation.get(1)?;
  let method = operation.get(2)?;
  let binding = previous.iter().rev().find(|raw| {
    js_trim(raw)
      .strip_prefix(name)
      .is_some_and(|tail| tail.trim_start().starts_with(['=', ':']))
  })?;
  let path = PreviewShape::PathAssign.captures(binding)?;
  if !binding[path.end()..].trim().is_empty() || super::bash::redact_noise(binding) != *binding {
    return None;
  }
  let action = match method {
    "write_text" | "write_bytes" => "write",
    other => other,
  };
  Some(format!("{action} {}", path_tail(path.get(3)?)))
}

fn python_preview_index(lines: &[String]) -> Option<usize> {
  let mut first = None;
  let mut call = None;
  let mut process = None;
  for (index, line) in lines.iter().enumerate() {
    let line = js_trim(line);
    if line.is_empty() {
      continue;
    }
    let shape = first_of(
      &[
        PreviewShape::Comment,
        PreviewShape::ImportLine,
        PreviewShape::Decorator,
        PreviewShape::Closers,
        PreviewShape::Compound,
        PreviewShape::FileOp,
        PreviewShape::BashCall,
        PreviewShape::SubprocessString,
        PreviewShape::SubprocessList,
        PreviewShape::MethodCall,
        PreviewShape::Call,
        PreviewShape::CallAssign,
      ],
      line,
    );
    match shape {
      Some((
        PreviewShape::Comment
        | PreviewShape::ImportLine
        | PreviewShape::Decorator
        | PreviewShape::Closers
        | PreviewShape::Compound,
        _,
      )) => continue,
      Some((PreviewShape::FileOp, _)) if PreviewShape::MethodCall.is_match(line) => {
        return Some(index);
      }
      Some((
        PreviewShape::BashCall
        | PreviewShape::SubprocessString
        | PreviewShape::SubprocessList
        | PreviewShape::MethodCall,
        capture,
      )) if capture.get(0).is_some_and(|m| m.len() == capture.end()) => {
        process.get_or_insert(index);
      }
      Some((PreviewShape::Call | PreviewShape::CallAssign | PreviewShape::FileOp, _)) => {
        call.get_or_insert(index);
      }
      Some(_) if PreviewShape::Call.is_match(line) => {
        call.get_or_insert(index);
      }
      _ => {}
    }
    first.get_or_insert(index);
  }
  process.or(call).or(first)
}

struct PythonStringScan {
  value: String,
  end: usize,
  closed: bool,
  unsupported_escape: bool,
}

fn is_unsupported_escape_char(ch: char) -> bool {
  matches!(
    ch,
    'x' | 'u' | 'U' | 'N' | 'a' | 'b' | 'f' | 'v' | '0'..='7'
  )
}

fn scan_python_string_literal(
  code: &str,
  start: usize,
  quote: &str,
  raw: bool,
) -> PythonStringScan {
  let mut value = String::new();
  let mut i = start;
  let mut unsupported_escape = false;
  let quote_bytes = quote.as_bytes();
  while i < code.len() {
    let ch = code[i..].chars().next().expect("char boundary");
    if ch == '\\' && i + 1 < code.len() {
      let next = code[i + 1..].chars().next().expect("char boundary");
      if raw {
        value.push('\\');
        value.push(next);
      } else {
        unsupported_escape |= is_unsupported_escape_char(next);
        match next {
          '\n' => {}
          '"' | '\'' | '\\' => value.push(next),
          'n' => value.push('\n'),
          'r' => value.push('\r'),
          't' => value.push('\t'),
          other => {
            value.push('\\');
            value.push(other);
          }
        }
      }
      i += 1 + next.len_utf8();
      continue;
    }
    if code.as_bytes()[i..].starts_with(quote_bytes) {
      return PythonStringScan {
        value,
        end: i + quote.len(),
        closed: true,
        unsupported_escape,
      };
    }
    if quote.len() == 1 && ch == '\n' {
      break;
    }
    value.push(ch);
    i += ch.len_utf8();
  }
  PythonStringScan {
    value,
    end: i,
    closed: false,
    unsupported_escape,
  }
}

/// # Panics
pub fn python_statement_lines(code: &str) -> Vec<String> {
  let mut lines: Vec<String> = code.split('\n').map(String::from).collect();
  let mut line = 0usize;
  let mut i = 0usize;
  while i < code.len() {
    let ch = code[i..].chars().next().expect("char boundary");
    if ch == '#' {
      let Some(nl) = code[i..].find('\n') else {
        break;
      };
      i += nl;
      continue;
    }
    if ch == '"' || ch == '\'' {
      let len = if code.as_bytes()[i..].starts_with(&[ch as u8; 3]) {
        3
      } else {
        1
      };
      let scan = scan_python_string_literal(code, i + len, &code[i..i + len], true);
      let start_line = line;
      for _ in code[i..scan.end].matches('\n') {
        line += 1;
        lines[line].clear();
      }
      if scan.closed && line > start_line {
        let column = scan.end - (code[..scan.end].rfind('\n').map_or(0, |p| p + 1));
        let rest = code[scan.end..].split('\n').next().unwrap_or_default();
        lines[line] = format!("{}{rest}", " ".repeat(column));
      }
      i = scan.end;
      continue;
    }
    if ch == '\n' {
      line += 1;
    }
    i += ch.len_utf8();
  }
  lines
}

fn extract_bash_skill_command(code: &str) -> Option<String> {
  let m = PreviewShape::BashCall.captures(code)?;
  if m.get(0)?.len() != m.end() {
    return None;
  }
  let quote = m.get(1)?;
  let start = m.end();
  let raw = code[..start - quote.len()].ends_with(['r', 'R']);
  let scan = scan_python_string_literal(code, start, quote, raw);
  if !scan.closed || scan.unsupported_escape {
    return None;
  }
  let rest = code[scan.end..].trim_start();
  if !rest.starts_with(',') && !rest.starts_with(')') {
    return None;
  }
  Some(scan.value)
}

pub fn preview_python_code(code: &str) -> CodePreview {
  let mut lines = python_statement_lines(code);
  for line in &mut lines {
    if let Some(prefix) = PreviewShape::Semicolon.find(line) {
      line.replace_range(..prefix.end(), "");
    }
  }
  let Some(index) = python_preview_index(&lines) else {
    return CodePreview::python(String::new());
  };
  let line = js_trim(&lines[index]);
  if line.ends_with('(') || PreviewShape::BashCall.is_match(line) {
    let raw = code
      .split_inclusive('\n')
      .take(index)
      .map(str::len)
      .sum::<usize>();
    let tail = &code[raw..];
    if let Some(start) = tail.find(line) {
      if let Some(command) = extract_bash_skill_command(&tail[start..]) {
        return preview_bash_command(&command);
      }
    }
  }
  if let Some(operation) = python_file_operation(line, &lines[..index]) {
    return CodePreview::python(descriptor(&operation));
  }
  if index > 0 && PreviewShape::DefLine.is_match(line) {
    let previous = js_trim(&lines[index - 1]);
    if PreviewShape::Decorator.is_match(previous) {
      return CodePreview::python(descriptor(&format!("{previous} {line}")));
    }
  }
  CodePreview::python(descriptor(line))
}

#[must_use]
pub fn preview_ipython_code(code: &str) -> CodePreview {
  let trimmed = js_trim_end(code);
  if let Some(cell) = parse_ipython_bash_cell(trimmed) {
    return preview_bash_command(&cell.body);
  }
  preview_python_code(trimmed)
}

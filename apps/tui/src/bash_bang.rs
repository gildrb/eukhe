use std::fmt::Write;

use eukhe_types::output::{bound_notice, OmittedOutput};

const TAIL_MAX_LINES: usize = 2000;
pub(crate) const TAIL_MAX_BYTES: usize = 50 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BashShortcut {
  pub command: String,
  pub excluded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BashBang {
  Bare,
  Run(BashShortcut),
}

#[must_use]
pub fn bash_prompt_info(line: &str) -> Option<(&'static str, usize)> {
  let trimmed = line.trim_start();
  let leading = line.chars().count() - trimmed.chars().count();
  if trimmed.starts_with("!!") {
    let hidden = leading + if trimmed.starts_with("!! ") { 3 } else { 2 };
    Some(("!! ", hidden))
  } else if trimmed.starts_with('!') {
    let hidden = leading + if trimmed.starts_with("! ") { 2 } else { 1 };
    Some(("! ", hidden))
  } else {
    None
  }
}

#[must_use]
pub fn parse_bash_bang(text: &str) -> Option<BashBang> {
  let rest = match text.strip_prefix("!!") {
    Some(rest) => rest,
    None if text.starts_with('!') => &text[1..],
    None => return None,
  };
  let command = rest.trim();
  if command.is_empty() {
    return Some(BashBang::Bare);
  }
  let excluded = text.starts_with("!!");
  Some(BashBang::Run(BashShortcut {
    command: command.to_string(),
    excluded,
  }))
}

#[must_use]
pub fn bash_output_to_text(
  output: &str,
  exit_code: Option<i64>,
  omitted: Option<&OmittedOutput>,
  artifact: Option<&str>,
) -> String {
  let mut text = if output.is_empty() {
    "(no output)".to_string()
  } else {
    let longest = output
      .match_indices('`')
      .map(|(start, _)| {
        output[start..]
          .chars()
          .take_while(|character| *character == '`')
          .count()
      })
      .max()
      .unwrap_or(0);
    let fence = "`".repeat(longest.saturating_add(1).max(3));
    format!("{fence}\n{output}\n{fence}")
  };
  match exit_code {
    Some(code) if code != 0 => {
      let _ = write!(text, "\n\nCommand exited with code {code}");
    }
    _ => {}
  }
  if omitted.is_some() || artifact.is_some() {
    text.push_str("\n\n");
    text.push_str(&bound_notice(omitted, artifact));
  }
  text
}

#[must_use]
pub fn truncate_tail(content: &str) -> (String, bool) {
  let total_bytes = content.len();
  let lines: Vec<&str> = content.split('\n').collect();
  if lines.len() <= TAIL_MAX_LINES && total_bytes <= TAIL_MAX_BYTES {
    return (content.to_string(), false);
  }
  let mut collected: Vec<&str> = Vec::new();
  let mut used_bytes = 0usize;
  for line in lines.iter().rev() {
    if collected.len() >= TAIL_MAX_LINES {
      break;
    }
    let line_bytes = line.len() + usize::from(!collected.is_empty());
    if used_bytes + line_bytes > TAIL_MAX_BYTES {
      break;
    }
    collected.push(line);
    used_bytes += line_bytes;
  }
  collected.reverse();
  (collected.join("\n"), true)
}

#[cfg(test)]
#[path = "bash_bang_tests.rs"]
mod tests;

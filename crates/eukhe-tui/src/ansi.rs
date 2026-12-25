use crate::style::Modifier;
use crate::Span;
use std::fmt::Write;

/// Remove all escape sequences (CSI, OSC, DCS, APC/PM/SOS, and ordinary
/// two-char escapes), leaving plain text -- the exact port of TS `stripAnsi`
/// (utils.ts:899): the common CSI form goes first (its regex fast path),
/// then the shared scanner (`escape_len`) handles the wider CSI grammar,
/// control strings, and malformed sequences. An ESC immediately before a
/// line separator stays (TS strips neither half of `ESC \n`).
///
/// # Panics
///
/// Cannot panic for any valid `str`: the internal `expect`s guard
/// byte-scan invariants (every visited index starts a char; the
/// two-char strip only runs once the following char exists).
#[must_use]
pub fn strip_ansi(text: &str) -> String {
  if !text.contains('\u{1b}') {
    return text.to_string();
  }
  // TS COMMON_CSI_REGEX: `\x1b\[[0-9;:?<=>]*[\x40-\x7e]`, anywhere in the
  // string (including inside control strings -- TS strips those too).
  let mut common_csi_stripped = String::with_capacity(text.len());
  let bytes = text.as_bytes();
  let mut i = 0;
  while i < bytes.len() {
    if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'[') {
      let mut j = i + 2;
      while j < bytes.len() && (0x30..=0x3f).contains(&bytes[j]) {
        j += 1;
      }
      if j < bytes.len() && (0x40..=0x7e).contains(&bytes[j]) {
        i = j + 1;
        continue;
      }
    }
    let c = text[i..].chars().next().expect("a char starts here");
    common_csi_stripped.push(c);
    i += c.len_utf8();
  }

  let input = common_csi_stripped;
  let mut result = String::with_capacity(input.len());
  let mut plain_start = 0usize;
  let mut escape_index = input.find('\u{1b}');
  while let Some(idx) = escape_index {
    if let Some(len) = crate::width::escape_len(&input[idx..]) {
      if plain_start < idx {
        result.push_str(&input[plain_start..idx]);
      }
      plain_start = idx + len;
    } else {
      let next = input[idx + 1..].chars().next();
      let strip_two =
        matches!(next, Some(c) if !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'));
      if strip_two {
        if plain_start < idx {
          result.push_str(&input[plain_start..idx]);
        }
        plain_start = idx + 1 + next.expect("strip_two implies a char").len_utf8();
      }
    }
    let from = (idx + 1).max(plain_start);
    escape_index = input[from..].find('\u{1b}').map(|p| from + p);
  }
  if plain_start < input.len() {
    result.push_str(&input[plain_start..]);
  }
  result
}

/// Encode a line as an ANSI string with SGR sequences. A style change
/// resets the previous span's attributes first, so a plain span after a
/// bold one is not painted bold.
#[must_use]
pub fn line_to_ansi(line: &[Span]) -> String {
  let mut out = String::new();
  let mut open = false;
  let mut current = crate::style::Style::default();
  for span in line {
    if span.style != current {
      if open {
        out.push_str("\x1b[0m");
        open = false;
      }
      if let Some(codes) = sgr_codes(span) {
        let _ = write!(out, "\x1b[{codes}m");
        open = true;
      }
      current = span.style;
    }
    out.push_str(&span.content);
  }
  if open {
    out.push_str("\x1b[0m");
  }
  out
}

fn sgr_codes(span: &Span) -> Option<String> {
  let mut parts: Vec<String> = Vec::new();
  if span.style.fg.is_some() || span.style.bg.is_some() || !span.style.add_modifier.is_empty() {
    if span.style.add_modifier.contains(Modifier::BOLD) {
      parts.push("1".into());
    }
    if span.style.add_modifier.contains(Modifier::ITALIC) {
      parts.push("3".into());
    }
    if span.style.add_modifier.contains(Modifier::UNDERLINED) {
      parts.push("4".into());
    }
    if span.style.add_modifier.contains(Modifier::CROSSED_OUT) {
      parts.push("9".into());
    }
    if span.style.add_modifier.contains(Modifier::REVERSED) {
      parts.push("7".into());
    }
    if span.style.add_modifier.contains(Modifier::DIM) {
      parts.push("2".into());
    }
    if let Some(fg) = span.style.fg {
      parts.push(fg.fg_sgr());
    }
    if let Some(bg) = span.style.bg {
      parts.push(bg.bg_sgr());
    }
  }
  if parts.is_empty() {
    None
  } else {
    Some(parts.join(";"))
  }
}

#[must_use]
pub fn raw_span(s: &str) -> Span {
  Span::raw(s.to_string())
}

#[cfg(test)]
#[path = "ansi_tests.rs"]
mod tests;

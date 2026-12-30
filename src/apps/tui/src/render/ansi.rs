use crate::render::style::Modifier;
use crate::Span;

/// # Panics
#[must_use]
pub fn strip_ansi(text: &str) -> String {
  if !text.contains('\u{1b}') {
    return text.to_string();
  }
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
    if let Some(len) = crate::render::width::escape_len(&input[idx..]) {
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

#[must_use]
pub fn line_to_ansi(line: &[Span]) -> String {
  let mut out = String::new();
  let mut open = false;
  let mut current = crate::render::style::Style::default();
  for span in line {
    if span.style != current {
      if open {
        out.push_str("\x1b[0m");
      }
      open = write_sgr(span, &mut out);
      current = span.style;
    }
    out.push_str(&span.content);
  }
  if open {
    out.push_str("\x1b[0m");
  }
  out
}

fn write_sgr(span: &Span, out: &mut String) -> bool {
  let style = span.style;
  if style.fg.is_none() && style.bg.is_none() && style.add_modifier.is_empty() {
    return false;
  }
  out.push_str("\x1b[");
  let mut first = true;
  for (modifier, code) in [
    (Modifier::BOLD, "1"),
    (Modifier::ITALIC, "3"),
    (Modifier::UNDERLINED, "4"),
    (Modifier::CROSSED_OUT, "9"),
    (Modifier::REVERSED, "7"),
    (Modifier::DIM, "2"),
  ] {
    if style.add_modifier.contains(modifier) {
      push_sgr_code(out, code, &mut first);
    }
  }
  if let Some(fg) = style.fg {
    push_sgr_code(out, &fg.fg_sgr(), &mut first);
  }
  if let Some(bg) = style.bg {
    push_sgr_code(out, &bg.bg_sgr(), &mut first);
  }
  out.push('m');
  true
}

fn push_sgr_code(out: &mut String, code: &str, first: &mut bool) {
  if *first {
    *first = false;
  } else {
    out.push(';');
  }
  out.push_str(code);
}

#[must_use]
pub fn raw_span(s: &str) -> Span {
  Span::raw(s.to_string())
}

#[cfg(test)]
mod tests;

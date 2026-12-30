pub(crate) fn is_invisible_format(c: char) -> bool {
  matches!(c as u32,
      0x00..=0x08 | 0x0B..=0x0C | 0x0E..=0x1F | 0x7F
      | 0x80..=0x9F
      | 0x200B..=0x200F
      | 0x202A..=0x202E
      | 0x2060..=0x2064
      | 0x2066..=0x2069
      | 0xFEFF | 0x00AD
  )
}

fn strip_escape_sequences(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut chars = text.chars().peekable();
  while let Some(c) = chars.next() {
    if c != '\x1b' {
      out.push(c);
      continue;
    }
    match chars.peek() {
      Some('[') => {
        chars.next();
        while let Some(&next) = chars.peek() {
          chars.next();
          if ('\u{40}'..='\u{7e}').contains(&next) {
            break;
          }
        }
      }
      Some(']') => {
        chars.next();
        let mut terminated = false;
        while let Some(next) = chars.next() {
          if next == '\x07' {
            terminated = true;
            break;
          }
          if next == '\x1b' && chars.peek() == Some(&'\\') {
            chars.next();
            terminated = true;
            break;
          }
        }
        if !terminated {
          break;
        }
      }
      Some(_) => {
        chars.next();
      }
      None => {}
    }
  }
  out
}

#[must_use]
pub fn text(raw: &str) -> String {
  strip_escape_sequences(raw)
    .chars()
    .filter(|c| !is_invisible_format(*c))
    .collect()
}

#[must_use]
pub fn line(raw: &str) -> String {
  text(raw).replace('\n', "\\n").replace('\t', "\\t")
}

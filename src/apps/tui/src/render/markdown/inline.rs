use super::MarkdownStyle;
use crate::render::style::Modifier;
use crate::{Line, Span};
#[must_use]
pub fn render_inline(text: &str, style: &MarkdownStyle) -> Line {
  render_inline_with_url_slots(text, style).0
}

#[must_use]
pub(crate) fn render_inline_with_url_slots(
  text: &str,
  style: &MarkdownStyle,
) -> (Line, Vec<usize>) {
  let mut output = InlineOutput::default();
  output.render(text, style, false);
  (output.spans, output.url_slots)
}

#[derive(Default)]
struct InlineOutput {
  spans: Line,
  url_slots: Vec<usize>,
}

impl InlineOutput {
  fn plain(&mut self, text: &str, style: &MarkdownStyle) {
    if !text.is_empty() {
      self.spans.push(Span::styled(text, style.body));
    }
  }

  fn link(&mut self, start: usize, label: &str, url: &str, style: &MarkdownStyle) {
    let spans = &mut self.spans[start..];
    for span in &mut *spans {
      span.style = span.style.add_modifier(Modifier::UNDERLINED);
    }
    if crate::render::hyperlinks::hyperlinks_enabled()
      && spans.iter().any(|span| !span.content.trim().is_empty())
    {
      let href = crate::render::hyperlinks::resolve_link_href(url);
      spans[0]
        .content
        .insert_str(0, &crate::render::hyperlinks::osc8_open(&href));
      spans[spans.len() - 1]
        .content
        .push_str(crate::render::hyperlinks::OSC8_CLOSE);
    } else if label != url && url.strip_prefix("mailto:") != Some(label) {
      let shown = crate::render::hyperlinks::sanitize_control_bytes(url.to_owned());
      self.url_slots.push(self.spans.len());
      self
        .spans
        .push(Span::styled(format!(" [{shown}]"), style.link_url));
    }
  }

  fn render(&mut self, text: &str, style: &MarkdownStyle, in_link: bool) {
    let start = self.spans.len();
    let bytes = text.as_bytes();
    let line_has_at = text.contains('@');
    let mut plain = 0;
    let mut i = 0;
    while i < bytes.len() {
      let c = bytes[i];
      if c == b'`' {
        if let Some(close) = find_closing(bytes, i + 1, c, 1) {
          self.plain(&text[plain..i], style);
          self
            .spans
            .push(Span::styled(&text[i + 1..close], style.code));
          i = close + 1;
          plain = i;
          continue;
        }
      }
      if c == b'[' {
        if let Some((end_label, close)) = link_bounds(bytes, i + 1) {
          self.plain(&text[plain..i], style);
          let label = &text[i + 1..end_label];
          let url = &text[end_label + 2..close];
          let first = self.spans.len();
          self.render(label, style, true);
          self.link(first, label, url, style);
          i = close + 1;
          plain = i;
          continue;
        }
      }
      if let Some((len, close, modifier)) = emphasis(bytes, i, style) {
        let inner = &text[i + len..close];
        if len == 3 || !inner.trim().is_empty() {
          self.plain(&text[plain..i], style);
          if len == 3 {
            self
              .spans
              .push(Span::styled(inner, style.body.add_modifier(modifier)));
          } else {
            let first = self.spans.len();
            self.render(inner, style, in_link);
            for span in &mut self.spans[first..] {
              span.style = span.style.add_modifier(modifier);
            }
          }
          i = close + len;
          plain = i;
          continue;
        }
        i += 1;
        continue;
      }
      let token = if c == b'<' {
        crate::render::autolink::angle_token(&text[i..])
      } else if !in_link && crate::render::autolink::bare_candidate(bytes, i, line_has_at) {
        crate::render::autolink::bare_token(&text[i..])
      } else {
        None
      };
      let Some(token) = token else {
        i += 1;
        continue;
      };
      self.plain(&text[plain..i], style);
      let first = self.spans.len();
      self
        .spans
        .push(Span::styled(token.text.clone(), style.body));
      self.link(first, &token.text, &token.href, style);
      i += token.raw.len();
      plain = i;
    }
    self.plain(&text[plain..], style);
    if self.spans.len() == start {
      self.spans.push(Span::raw(""));
    }
  }
}

fn link_bounds(bytes: &[u8], from: usize) -> Option<(usize, usize)> {
  let label = find_closing(bytes, from, b']', 1)?;
  if bytes.get(label + 1) != Some(&b'(') {
    return None;
  }
  let mut depth = 0usize;
  let mut i = label + 2;
  while i < bytes.len() {
    if bytes[i] == b')' {
      if depth == 0 {
        return Some((label, i));
      }
      depth -= 1;
    } else if bytes[i] == b'(' {
      depth += 1;
    } else if bytes[i] == b'\\' {
      i += 1;
    }
    i += 1;
  }
  None
}

fn emphasis(bytes: &[u8], i: usize, style: &MarkdownStyle) -> Option<(usize, usize, Modifier)> {
  let c = bytes[i];
  if !matches!(c, b'*' | b'_' | b'~') {
    return None;
  }
  if c != b'~' && bytes[i..].starts_with(&[c; 3]) {
    if let Some(close) = find_closing(bytes, i + 3, c, 3) {
      return Some((3, close, style.bold | style.italic));
    }
  }
  let (len, modifier) = if c == b'~' {
    if bytes.get(i + 1) != Some(&c) {
      return None;
    }
    (2, style.strikethrough)
  } else if bytes.get(i + 1) == Some(&c) {
    (2, style.bold)
  } else {
    (1, style.italic)
  };
  find_closing(bytes, i + len, c, len).map(|close| (len, close, modifier))
}

fn find_closing(bytes: &[u8], from: usize, delim: u8, len: usize) -> Option<usize> {
  bytes[from..]
    .windows(len)
    .position(|run| run.iter().all(|&c| c == delim))
    .map(|offset| from + offset)
}

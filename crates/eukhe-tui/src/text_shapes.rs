use eukhe_bend::rules::shape::{all, first, Fit};

pub(crate) trait TextShape: Copy {
  fn id(self) -> u32;

  fn is_match(self, text: &str) -> bool {
    first(&[self.id()], text).is_some()
  }

  fn captures(self, text: &str) -> Option<Caps<'_>> {
    let (_, fit) = first(&[self.id()], text)?;
    let mut bytes = ByteCursor::new(text);
    Some(Caps::new(text, &mut bytes, fit))
  }

  fn captures_iter(self, text: &str) -> Vec<Caps<'_>> {
    let mut bytes = ByteCursor::new(text);
    all(self.id(), text)
      .into_iter()
      .map(|fit| Caps::new(text, &mut bytes, fit))
      .collect()
  }

  fn find(self, text: &str) -> Option<Match<'_>> {
    let (_, fit) = first(&[self.id()], text)?;
    let mut bytes = ByteCursor::new(text);
    Some(Match::new(text, &mut bytes, &fit))
  }

  fn char_spans(self, text: &str) -> Vec<(usize, usize)> {
    all(self.id(), text)
      .into_iter()
      .map(|fit| (fit.start, fit.end))
      .collect()
  }

  fn replace(self, text: &str, template: &str) -> String {
    let Some((_, fit)) = first(&[self.id()], text) else {
      return text.to_string();
    };
    splice(text, vec![fit], template)
  }

  fn replace_all(self, text: &str, template: &str) -> String {
    splice(text, all(self.id(), text), template)
  }

  fn split(self, text: &str) -> Vec<&str> {
    let mut bytes = ByteCursor::new(text);
    let mut parts = Vec::new();
    let mut last = 0;
    for fit in all(self.id(), text) {
      parts.push(&text[last..bytes.at(fit.start)]);
      last = bytes.at(fit.end);
    }
    parts.push(&text[last..]);
    parts
  }
}

pub(crate) fn first_of<'t, S: TextShape>(shapes: &[S], text: &'t str) -> Option<(S, Caps<'t>)> {
  let ids: Vec<u32> = shapes.iter().map(|shape| shape.id()).collect();
  let (index, fit) = first(&ids, text)?;
  let mut bytes = ByteCursor::new(text);
  Some((shapes[index], Caps::new(text, &mut bytes, fit)))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Match<'t> {
  text: &'t str,
  start: usize,
  end: usize,
}

impl<'t> Match<'t> {
  fn new(text: &'t str, bytes: &mut ByteCursor<'t>, fit: &Fit) -> Self {
    let start = bytes.at(fit.start);
    let end = bytes.at(fit.end);
    Match {
      text: &text[start..end],
      start,
      end,
    }
  }

  pub(crate) fn as_str(&self) -> &'t str {
    self.text
  }

  pub(crate) fn start(&self) -> usize {
    self.start
  }

  pub(crate) fn end(&self) -> usize {
    self.end
  }
}

#[derive(Clone, Debug)]
pub(crate) struct Caps<'t> {
  whole: Match<'t>,
  groups: Vec<Option<String>>,
}

impl<'t> Caps<'t> {
  fn new(text: &'t str, bytes: &mut ByteCursor<'t>, fit: Fit) -> Self {
    Caps {
      whole: Match::new(text, bytes, &fit),
      groups: fit.captures,
    }
  }

  pub(crate) fn get(&self, index: usize) -> Option<&str> {
    if let Some(group) = index.checked_sub(1) {
      self.groups.get(group)?.as_deref()
    } else {
      Some(self.whole.as_str())
    }
  }

  pub(crate) fn end(&self) -> usize {
    self.whole.end()
  }
}

struct ByteCursor<'t> {
  text: &'t str,
  chars: usize,
  byte: usize,
}

impl<'t> ByteCursor<'t> {
  fn new(text: &'t str) -> Self {
    ByteCursor {
      text,
      chars: 0,
      byte: 0,
    }
  }

  fn at(&mut self, index: usize) -> usize {
    if index < self.chars {
      self.chars = 0;
      self.byte = 0;
    }
    for ch in self.text[self.byte..].chars() {
      if self.chars == index {
        break;
      }
      self.byte += ch.len_utf8();
      self.chars += 1;
    }
    self.byte
  }
}

fn splice(text: &str, fits: Vec<Fit>, template: &str) -> String {
  let mut bytes = ByteCursor::new(text);
  let mut out = String::with_capacity(text.len());
  let mut last = 0;
  for fit in fits {
    let caps = Caps::new(text, &mut bytes, fit);
    out.push_str(&text[last..caps.whole.start()]);
    expand(template, &caps, &mut out);
    last = caps.whole.end();
  }
  out.push_str(&text[last..]);
  out
}

fn expand(template: &str, caps: &Caps<'_>, out: &mut String) {
  let mut rest = template;
  while let Some(dollar) = rest.find('$') {
    out.push_str(&rest[..dollar]);
    rest = &rest[dollar + 1..];
    if let Some(after) = rest.strip_prefix('$') {
      out.push('$');
      rest = after;
      continue;
    }
    let name_len = rest
      .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
      .unwrap_or(rest.len());
    if name_len == 0 {
      out.push('$');
      continue;
    }
    if let Ok(index) = rest[..name_len].parse::<usize>() {
      out.push_str(caps.get(index).unwrap_or(""));
    }
    rest = &rest[name_len..];
  }
  out.push_str(rest);
}

use std::collections::BTreeMap;
use std::fmt::Write as _;

use eukhe_bend::rules::optchat::Node;

use super::{BLOCK, NODE, PLACEHOLDER, VIEW_CEILING};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Part {
  pub l: u32,
  pub i: u64,
}

impl Part {
  pub(crate) fn at(id: u64, count: u64, total: u64) -> Option<Self> {
    (count.is_power_of_two() && id.is_multiple_of(count) && id.checked_add(count)? <= total).then(
      || Self {
        l: count.trailing_zeros(),
        i: id / count,
      },
    )
  }

  pub(crate) fn fits(self, total: u64) -> bool {
    self.l < 64 && self.i < total >> self.l
  }

  pub(crate) fn children(self) -> [Self; 2] {
    let l = self.l - 1;
    let i = self.i * 2;
    [Self { l, i }, Self { l, i: i + 1 }]
  }

  pub(crate) fn start(self) -> u64 {
    self.i << self.l
  }

  pub(crate) fn count(self) -> u64 {
    1 << self.l
  }

  pub(crate) fn end(self) -> u64 {
    (self.i + 1) << self.l
  }
}

impl From<Part> for Node {
  fn from(part: Part) -> Node {
    Node {
      l: part.l,
      i: part.i,
    }
  }
}

impl From<Node> for Part {
  fn from(node: Node) -> Part {
    Part {
      l: node.l,
      i: node.i,
    }
  }
}

pub(crate) trait NodeTexts {
  fn node_text(&self, part: Part) -> Option<&str>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct View {
  parts: Vec<Part>,
  size: usize,
}

impl View {
  pub(crate) fn fold(
    total: u64,
    merges: impl IntoIterator<Item = Part>,
    tree: &impl NodeTexts,
  ) -> (View, Vec<Part>) {
    let mut by_start: BTreeMap<u64, Part> = (0..total).map(|i| (i, Part { l: 0, i })).collect();
    let mut skipped = Vec::new();
    for parent in merges {
      if parent.l == 0 || !parent.fits(total) {
        skipped.push(parent);
        continue;
      }
      let [left, right] = parent.children();
      if by_start.get(&left.start()) != Some(&left) || by_start.get(&right.start()) != Some(&right)
      {
        skipped.push(parent);
        continue;
      }
      by_start.remove(&right.start());
      by_start.insert(left.start(), parent);
    }
    (View::of(by_start.into_values().collect(), tree), skipped)
  }

  pub(crate) fn of(parts: Vec<Part>, tree: &impl NodeTexts) -> View {
    let size = parts.iter().map(|part| line_text(*part, tree).len()).sum();
    View { parts, size }
  }

  pub(crate) fn parts(&self) -> &[Part] {
    &self.parts
  }

  fn contains(parts: &[Part], part: Part) -> bool {
    parts
      .binary_search_by_key(&part.start(), |known| known.start())
      .is_ok_and(|at| parts[at] == part)
  }

  pub(crate) fn size(&self) -> usize {
    self.size
  }

  pub(crate) fn append(&mut self, i: u64, tree: &impl NodeTexts) {
    let part = Part { l: 0, i };
    self.size += line_text(part, tree).len();
    self.parts.push(part);
  }

  pub(crate) fn part_built(&mut self, part: Part, tree: &impl NodeTexts) {
    if part.l == 0 && Self::contains(&self.parts, part) {
      self.size = self.size - PLACEHOLDER.len() + line_text(part, tree).len();
    }
  }

  pub(crate) fn first_unbuilt(&self, total: u64, tree: &impl NodeTexts) -> u64 {
    self
      .parts
      .iter()
      .find(|part| tree.node_text(**part).is_none())
      .map_or(total, |part| part.start())
  }

  pub(crate) fn kept(&self, end: u64) -> &[Part] {
    if self.parts.last().is_none_or(|part| part.start() < end) {
      return &self.parts;
    }
    let starts: Vec<u64> = self.parts.iter().map(|part| part.start()).collect();
    let kept = eukhe_bend::rules::thread::history_lines(end, 0, &starts);
    &self.parts[..kept.min(self.parts.len())]
  }

  pub(crate) fn settled(&self, end: u64, tree: &impl NodeTexts) -> bool {
    self
      .parts
      .iter()
      .take_while(|part| part.start() < end)
      .all(|part| tree.node_text(*part).is_some())
  }

  pub(crate) fn render(&self, tree: &impl NodeTexts) -> String {
    render_parts(&self.parts, tree, VIEW_CEILING)
  }
}

pub(crate) fn render_parts(parts: &[Part], tree: &impl NodeTexts, ceiling: usize) -> String {
  let Ok(text) = render_with(parts, tree, ceiling, |_| {
    Ok::<_, std::convert::Infallible>(PLACEHOLDER)
  });
  text
}

pub(crate) fn render_with<S: AsRef<str>, E>(
  parts: &[Part],
  tree: &impl NodeTexts,
  ceiling: usize,
  fallback: impl Fn(u64) -> Result<S, E>,
) -> Result<String, E> {
  const HEADER: usize = 43;
  let mut bytes = "<chat>\n</chat>".len();
  let mut split = parts.len();
  for (at, &part) in parts.iter().enumerate().rev() {
    let digits = part.start().max(1).ilog10() + part.count().ilog10() + 2;
    bytes += digits as usize + 3 + tree.node_text(part).map_or(NODE, str::len);
    if bytes <= ceiling / 2 {
      split = at;
    }
    if bytes > ceiling {
      break;
    }
  }
  let mut out = String::with_capacity(bytes.min(ceiling));
  out.push_str("<chat>\n");
  let (mut old, recent) = parts.split_at(if bytes > ceiling { split } else { 0 });
  if let Some(last) = old.last() {
    struct Visible<'a, T>(&'a [Part], &'a T);
    impl<T: NodeTexts> NodeTexts for Visible<'_, T> {
      fn node_text(&self, part: Part) -> Option<&str> {
        if View::contains(self.0, part) {
          self.1.node_text(part)
        } else {
          None
        }
      }
    }
    let visible = Visible(old, tree);
    let end = last.end();
    let slot = (NODE + HEADER).min(ceiling / 2 / 64);
    let slots = (ceiling / 2 / slot) as u64;
    let mut level = 0;
    while (end >> level) + u64::from(level) > slots {
      level += 1;
    }
    while let Some(&first) = old.first() {
      let l = level.max(first.l).min((end - first.start()).ilog2());
      let part = Part {
        l,
        i: first.start() >> l,
      };
      write_line(&mut out, part, &visible, slot - HEADER, &fallback)?;
      old = &old[old.partition_point(|p| p.start() < part.end())..];
    }
  }
  for &part in recent {
    write_line(&mut out, part, tree, NODE, &fallback)?;
  }
  out.push_str("</chat>");
  Ok(out)
}

pub(crate) fn write_line<S: AsRef<str>, E>(
  out: &mut String,
  part: Part,
  tree: &impl NodeTexts,
  limit: usize,
  fallback: &impl Fn(u64) -> Result<S, E>,
) -> Result<(), E> {
  const GAP: &str = " … ";
  let _ = write!(out, "{}+{}|", part.start(), part.count());
  let cue = |out: &mut String, mut node: Part, bytes: usize| {
    let raw;
    let text = loop {
      if let Some(text) = tree.node_text(node) {
        break text;
      }
      if node.l == 0 {
        raw = fallback(node.i)?;
        break raw.as_ref();
      }
      node = node.children()[0];
    };
    let text = &text[..text.floor_char_boundary(bytes)];
    if text.contains(['\r', '\n']) {
      push_flattened(out, text);
    } else {
      out.push_str(text);
    }
    Ok::<_, E>(())
  };
  if part.l > 0 && tree.node_text(part).is_none() {
    let [left, right] = part.children();
    let half = (limit - GAP.len()) / 2;
    cue(out, left, half)?;
    out.push_str(GAP);
    cue(out, right, half)?;
  } else {
    cue(out, part, limit)?;
  }
  out.push('\n');
  Ok(())
}

pub(crate) fn tiled_end(parts: &[Part], total: u64) -> Option<u64> {
  let mut end = 0u64;
  for part in parts {
    if part.l >= 63 || !part.fits(total) || part.start() != end {
      return None;
    }
    end = part.end();
  }
  Some(end)
}

pub(crate) fn line_text(part: Part, tree: &impl NodeTexts) -> &str {
  tree.node_text(part).unwrap_or(PLACEHOLDER)
}

pub(crate) fn flatten(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  push_flattened(&mut out, text);
  out
}

fn push_flattened(out: &mut String, text: &str) {
  let mut rest = text;
  while let Some(at) = rest.find(['\r', '\n']) {
    out.push_str(&rest[..at]);
    let skip =
      1 + usize::from(rest.as_bytes()[at] == b'\r' && rest.as_bytes().get(at + 1) == Some(&b'\n'));
    rest = &rest[at + skip..];
    out.push(' ');
  }
  out.push_str(rest);
}

pub(crate) fn pieces(text: &str) -> Vec<String> {
  let lines = text.matches('\n').count();
  let blocks = lines.saturating_sub(1) / BLOCK;
  if blocks == 0 {
    return vec![text.to_string()];
  }
  let keep = 1 + blocks * BLOCK;
  let cut = text
    .match_indices('\n')
    .nth(keep - 1)
    .map_or(text.len(), |(at, _)| at + 1);
  vec![text[..cut].to_string(), text[cut..].to_string()]
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;

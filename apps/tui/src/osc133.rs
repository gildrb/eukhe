use crate::Line;

pub const ZONE_START: &str = "\x1b]133;A\x07";
pub const ZONE_END: &str = "\x1b]133;B\x07";

pub const ZONE_END_PREFIX: &str = "\x1b]133;B\x07\x1b]133;C\x07";

pub fn mark_start(line: &mut Line) {
  line.insert(0, crate::Span::raw(ZONE_START));
}

pub fn mark_end(line: &mut Line) {
  line.insert(0, crate::Span::raw(ZONE_END_PREFIX));
}

pub(crate) fn mark_message(rows: &mut [Line]) {
  if let Some((first, rest)) = rows.split_first_mut() {
    mark_start(first);
    mark_end(rest.last_mut().unwrap_or(first));
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RowMarkers {
  pub start: bool,
  pub end: bool,
}

#[must_use]
pub fn row_markers(line: &Line) -> RowMarkers {
  let joined: String = line.iter().map(|s| s.content.as_str()).collect();
  let mut markers = RowMarkers::default();
  if joined.starts_with(ZONE_START) {
    markers.start = true;
  }
  if joined.starts_with(ZONE_END_PREFIX) {
    markers.end = true;
  }
  markers
}

pub fn strip(line: &mut Line) {
  line.retain(|span| !markers_only(&span.content));
}

fn markers_only(content: &str) -> bool {
  let mut rest = content;
  loop {
    if rest.starts_with(ZONE_START) {
      rest = &rest[ZONE_START.len()..];
    } else if rest.starts_with(ZONE_END_PREFIX) {
      rest = &rest[ZONE_END_PREFIX.len()..];
    } else {
      break;
    }
  }
  !content.is_empty() && rest.is_empty()
}

#[cfg(test)]
#[path = "osc133_tests.rs"]
mod tests;

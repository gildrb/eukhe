use super::*;
use crate::Span;

fn row() -> Line {
  vec![Span::raw("hello"), Span::raw(" world")]
}

#[test]
fn markers_wrap_first_and_last_rows() {
  let mut first = row();
  mark_start(&mut first);
  assert_eq!(first[0].content, ZONE_START);
  assert!(row_markers(&first).start);

  let mut last = row();
  mark_end(&mut last);
  assert_eq!(last[0].content, ZONE_END_PREFIX);
  let markers = row_markers(&last);
  assert!(markers.end && !markers.start);
}

#[test]
fn strip_removes_marker_spans_only() {
  let mut line = row();
  mark_start(&mut line);
  strip(&mut line);
  let joined: String = line.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(joined, "hello world");

  let mut only_marker = vec![Span::raw(ZONE_START)];
  strip(&mut only_marker);
  assert_eq!(only_marker.len(), 0);
}

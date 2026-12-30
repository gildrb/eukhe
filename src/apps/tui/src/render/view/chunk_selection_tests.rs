use super::chunk_selection;

/// A fully-covered line highlights to the chunk's own end (the
/// chunk-local length), not `chunk length - source start` -- wrapped
/// continuations keep their highlight (Bugbot round-1 fix).
#[test]
fn wrapped_chunks_on_fully_covered_lines_highlight_to_their_end() {
  let sel = Some(((0, 10), (2, 5)));
  // A wrapped continuation chunk of line 1 (source cols 20..30).
  let range = chunk_selection(sel, 1, 20, "wrapped text");
  assert_eq!(range, Some((0, 12)), "the whole chunk highlights");
  // The selection's ending line converts its source column.
  let range = chunk_selection(sel, 2, 0, "abcde");
  assert_eq!(range, Some((0, 5)));
  // A chunk the selection ends before does not highlight.
  let range = chunk_selection(sel, 2, 6, "fgh");
  assert_eq!(range, None);
  let range = chunk_selection(sel, 0, 0, "01234567890123456789");
  assert_eq!(range, Some((10, 20)));
  let range = chunk_selection(sel, 0, 10, "0123456789");
  assert_eq!(
    range,
    Some((0, 10)),
    "the selection starts at this chunk's start"
  );
  let range = chunk_selection(sel, 0, 5, "01234");
  assert_eq!(range, None, "the selection starts after this chunk ends");
}

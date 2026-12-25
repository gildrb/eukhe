use std::collections::BTreeMap;

use super::*;
use crate::record::Member;

/// The last complete line of `text` as the backward search finds it,
/// chunk by chunk of `size` bytes.
fn last_line(text: &str, size: usize) -> Option<(u64, u64)> {
  let len = text.len() as u64;
  let (mut to, mut end) = (len, None);
  loop {
    let from = to.saturating_sub(size as u64);
    let bytes = &text.as_bytes()[usize::try_from(from).ok()?..usize::try_from(to).ok()?];
    match search(bytes, from, end) {
      Search::Line { start, end } => return Some((start, end)),
      Search::Empty => return None,
      Search::Before { end: found } => (to, end) = (from, found),
    }
  }
}

#[test]
fn the_last_complete_line_is_found_across_chunks() {
  let long = "x".repeat(10);
  let text = format!("a\n{long}\ntorn");
  let line = Some((2, 2 + 10 + 1));
  for size in [1, 2, 3, 4, 7, 16, 64] {
    assert_eq!(last_line(&text, size), line, "chunk {size}");
  }
  assert_eq!(last_line(&format!("{long}\n"), 3), Some((0, 11)));
  assert_eq!(last_line("torn", 3), None);
  assert_eq!(last_line("", 3), None);
}

/// A last record longer than a chunk reads whole, and a torn line
/// after it is marked to be cut.
#[test]
fn a_last_record_longer_than_a_chunk_reads_whole() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("a.jsonl");
  let state = State {
    next_id: 7,
    members: BTreeMap::from([("m".repeat(3 * CHUNK_BYTES), Member::default())]),
    ..State::default()
  };
  let line = serde_json::json!({ "seq": 4, "state": state }).to_string();
  std::fs::write(&path, format!("{{}}\n{line}\n{{\"seq\":5")).unwrap();
  let file = File::open(&path).unwrap();
  let len = file.metadata().unwrap().len();
  let tail = read_tail(&path, &file, len).unwrap();
  let last = tail.last.unwrap();
  assert_eq!((last.seq, last.state), (4, state));
  assert_eq!(
    (tail.end, tail.after, tail.line_len),
    (3 + line.len() as u64 + 1, After::Torn, line.len())
  );
}

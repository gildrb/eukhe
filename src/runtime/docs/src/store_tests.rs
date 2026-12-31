use super::*;

#[test]
fn file_hash_matches_typescript() {
  assert_eq!(file_hash("a \n b\t\r\nc"), "80BA");
  assert_eq!(file_hash("hello\n"), "5BF9");
  assert_eq!(file_hash(""), "5D05");
}

#[test]
fn snapshots_deduplicate_promote_and_union_seen_lines() {
  let store = EditStore::new();
  let path = Path::new("a.ts");
  let first = store.record(path, "one", Some(&[1]));
  store.record(path, "two", Some(&[2]));
  assert_eq!(&*store.head(path).unwrap().text, "two");
  assert_eq!(store.record(path, "one", Some(&[3])), first);
  let head = store.head(path).unwrap();
  assert_eq!(&*head.text, "one");
  assert_eq!(head.seen_lines.unwrap(), BTreeSet::from([1, 3]));
}

#[test]
fn version_and_lru_limits_are_enforced() {
  let store = EditStore::with_limits(2, 2, usize::MAX);
  for text in ["one", "two", "three"] {
    store.record(Path::new("a"), text, None);
  }
  assert!(store.by_content(Path::new("a"), "one").is_none());
  store.record(Path::new("b"), "b", None);
  assert!(store.head(Path::new("a")).is_some());
  store.record(Path::new("c"), "c", None);
  assert!(store.head(Path::new("b")).is_none());
  assert!(store.head(Path::new("a")).is_some());
}

#[test]
fn total_limit_counts_utf16_units() {
  let store = EditStore::with_limits(10, 4, 4);
  store.record(Path::new("old"), "😀", None); // history cost: 1 + 2 units
  store.record(Path::new("new"), "ab", None); // total 6, evicts old
  assert!(store.head(Path::new("old")).is_none());
}

#[test]
fn total_limit_tracks_truncation_and_relocation() {
  let store = EditStore::with_limits(8, 2, 8);
  let from = Path::new("from");
  let to = Path::new("to");
  store.record(from, "abcd", None);
  store.record(from, "é", None);
  store.record(from, "xy", None);
  store.record(to, "123", None);
  assert!(store.head(from).is_some());

  store.relocate(from, to);
  store.record(Path::new("next"), "abc", None);
  assert!(store.by_content(to, "é").is_some());
  store.record(Path::new("last"), "abcd", None);
  assert!(store.head(to).is_none());
}

#[test]
fn relocation_merges_and_rewrites_paths() {
  let store = EditStore::new();
  let shared = store.record(Path::new("from"), "same", Some(&[1]));
  store.record(Path::new("to"), "older", None);
  store.relocate(Path::new("from"), Path::new("to"));
  assert!(store.head(Path::new("from")).is_none());
  assert_eq!(
    store.by_hash(Path::new("to"), &shared).unwrap().path,
    Path::new("to")
  );
}

#[test]
fn parses_seen_line_boundaries_only() {
  assert_eq!(
    seen_lines_from_body("1:x\n*20-30:{ … }\n nope\n 7:y"),
    vec![1, 20, 30, 7]
  );
}

#[test]
fn clipboard_batch_fork_and_commit_preserve_named_only() {
  let store = EditStore::new();
  let initial = Clipboard {
    named: Some(HashMap::from([("a".into(), vec!["one".into()])])),
    lines: Some(vec!["anonymous".into()]),
    ..Default::default()
  };
  store.commit_clipboard(&initial);
  let mut batch = store.start_clipboard_batch();
  assert!(batch.lines.is_none());
  let mut fork = batch.fork();
  fork
    .named
    .as_mut()
    .unwrap()
    .insert("b".into(), vec!["two".into()]);
  store.commit_clipboard(&fork);
  batch = store.start_clipboard_batch();
  assert_eq!(batch.named.unwrap().len(), 2);
}

#[test]
fn noop_counter_resets_for_new_payload_and_commit() {
  let store = EditStore::new();
  let path = Path::new("a");
  let hash = payload_hash("edit");
  assert_eq!(store.record_noop(path, hash), (1, false));
  assert_eq!(store.record_noop(path, hash), (2, false));
  assert_eq!(store.record_noop(path, hash), (3, true));
  assert_eq!(
    store.record_noop(path, payload_hash("different")),
    (1, false)
  );
  store.reset_noop(path);
  assert_eq!(store.record_noop(path, hash), (1, false));
}

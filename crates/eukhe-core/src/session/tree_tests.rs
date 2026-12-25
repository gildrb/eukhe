use super::super::parse_session_entries;
use super::*;

#[test]
fn tree_paths_and_labels() {
  let content = r#"
{"type":"session","id":"s1","timestamp":"2024-01-01T00:00:00.000Z","cwd":"/w","version":3}
{"type":"custom","id":"a","parentId":null,"timestamp":"2024-01-01T00:00:01.000Z","customType":"x"}
{"type":"custom","id":"b","parentId":"a","timestamp":"2024-01-01T00:00:02.000Z","customType":"x"}
{"type":"custom","id":"c","parentId":"a","timestamp":"2024-01-01T00:00:03.000Z","customType":"x"}
{"type":"label","id":"l1","parentId":"c","timestamp":"2024-01-01T00:00:04.000Z","targetId":"b","label":"checkpoint"}
{"type":"label","id":"l2","parentId":"c","timestamp":"2024-01-01T00:00:05.000Z","targetId":"b"}
"#;
  let entries = parse_session_entries(content);
  let tree = SessionTree::build(&entries);
  // Branch roots: parentless entries (excluding the header).
  assert_eq!(
    tree
      .children
      .get(&Some("a".to_string()))
      .map(std::vec::Vec::len),
    Some(2)
  );
  // Path to c: a -> c.
  let path = tree.path_to(&entries, "c");
  let ids: Vec<&str> = path.iter().map(|&i| entries[i].id().unwrap()).collect();
  assert_eq!(ids, vec!["a", "c"]);
  // Label was set then cleared by the second label entry.
  assert_eq!(get_label(&tree, "b"), Some(None));
  assert_eq!(tree.default_leaf(&entries).as_deref(), Some("l2"));
}

use super::*;
use serde_json::Map;

fn node(id: &str, parent: Option<&str>, timestamp: &str) -> TreeNodeData {
  TreeNodeData {
    entry: FileEntry::Custom {
      payload: eukhe_types::session::CustomEntry {
        custom_type: "x".to_string(),
        data: None,
        rest: Map::default(),
      },
      base: eukhe_types::session::EntryBase {
        id: Some(id.to_string()),
        parent_id: parent.map(str::to_string),
        timestamp: Some(timestamp.to_string()),
        rest: Map::default(),
      },
    },
    label: None,
    label_timestamp: None,
  }
}

#[test]
fn builds_tree_with_timestamp_sorted_siblings() {
  let flat = vec![
    node("root", None, "2024-01-01T00:00:01.000Z"),
    node("b", Some("root"), "2024-01-01T00:00:03.000Z"),
    node("a", Some("root"), "2024-01-01T00:00:02.000Z"),
    node("orphan", Some("missing"), "2024-01-01T00:00:04.000Z"),
  ];
  let tree = build_tree(flat);
  let root_ids: Vec<&str> = tree.iter().map(|n| n.id().unwrap()).collect();
  // The parentless entry and the orphan both become roots.
  assert_eq!(root_ids, vec!["root", "orphan"]);
  let children: Vec<&str> = tree[0].children.iter().map(|n| n.id().unwrap()).collect();
  assert_eq!(children, vec!["a", "b"], "oldest sibling first");
}

#[test]
fn deep_chain_builds_and_tears_down_iteratively() {
  let depth = 50_000;
  let mut flat: Vec<TreeNodeData> = Vec::with_capacity(depth);
  let mut parent: Option<String> = None;
  for step in 0..depth {
    let id = format!("n{step}");
    flat.push(node(&id, parent.as_deref(), "2024-01-01T00:00:00.000Z"));
    parent = Some(id);
  }
  let tree = build_tree(flat);
  assert_eq!(tree.len(), 1);
  // The count itself walks a worklist: the test must never recurse
  // per level either.
  let mut seen = 0usize;
  let mut rest: Vec<&TreeNode> = tree.iter().collect();
  while let Some(current) = rest.pop() {
    seen += 1;
    rest.extend(current.children.iter());
  }
  assert_eq!(seen, depth);
  // Teardown drains through the worklist, never the call stack.
  drop(tree);
}

#[test]
fn parent_cycle_never_reaches_the_tree() {
  let flat = vec![
    node("a", Some("b"), "2024-01-01T00:00:00.000Z"),
    node("b", Some("a"), "2024-01-01T00:00:01.000Z"),
    node("r", None, "2024-01-01T00:00:02.000Z"),
  ];
  let tree = build_tree(flat);
  let root_ids: Vec<Option<&str>> = tree.iter().map(|n| n.id()).collect();
  assert_eq!(root_ids, vec![Some("r")]);
}

#[test]
fn self_parent_entry_is_a_root() {
  // TS treats `parentId === entry.id` as no parent: the entry is a
  // root, never its own child.
  let flat = vec![
    node("s", Some("s"), "2024-01-01T00:00:00.000Z"),
    node("c", Some("s"), "2024-01-01T00:00:01.000Z"),
  ];
  let tree = build_tree(flat);
  let root_ids: Vec<Option<&str>> = tree.iter().map(|n| n.id()).collect();
  assert_eq!(root_ids, vec![Some("s")]);
  let child_ids: Vec<Option<&str>> = tree[0].children.iter().map(|n| n.id()).collect();
  assert_eq!(child_ids, vec![Some("c")]);
}

#[test]
fn parses_wire_flat_nodes() {
  let data = serde_json::json!({
      "flatNodes": [{
          "entry": {
              "type": "custom",
              "id": "c1",
              "parentId": null,
              "timestamp": "2024-01-01T00:00:00.000Z",
              "customType": "x"
          },
          "label": "mark",
          "labelTimestamp": "2024-01-02T00:00:00.000Z"
      }],
      "leafId": "c1"
  });
  let flat = parse_flat_nodes(&data);
  assert_eq!(flat.len(), 1);
  assert_eq!(flat[0].entry.id(), Some("c1"));
  assert_eq!(flat[0].label.as_deref(), Some("mark"));
}

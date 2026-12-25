use super::*;

fn namespace(name: &str, description: Option<&str>, prefix: &str) -> CodemodeNamespace {
  CodemodeNamespace {
    name: name.to_owned(),
    description: description.map(str::to_owned),
    instructions: None,
    prefix: prefix.to_owned(),
  }
}

#[test]
fn namespace_is_longest_prefix() {
  let namespaces = vec![
    namespace("a", None, "mcp__"),
    namespace("b", None, "mcp__docs__"),
    namespace("c", None, "mcp__docs__"),
  ];
  assert_eq!(
    namespace_of("mcp__docs__search", &namespaces),
    Some(&namespaces[1])
  );
  assert_eq!(namespace_of("mcp__x", &namespaces), Some(&namespaces[0]));
  assert_eq!(namespace_of("read", &namespaces), None);
}

fn entry(name: &str, cost: usize) -> Entry {
  Entry {
    name: name.to_owned(),
    section: String::new(),
    cost,
  }
}

#[test]
fn catalog_is_round_robin_by_cost() {
  let groups = vec![
    Group {
      namespace: None,
      entries: vec![entry("a1", 5), entry("a2", 1)],
    },
    Group {
      namespace: None,
      entries: Vec::new(),
    },
    Group {
      namespace: None,
      entries: vec![entry("b1", 3), entry("b2", 3)],
    },
  ];
  assert_eq!(
    select_catalog(&groups, 8),
    HashSet::from(["a2", "b1", "b2"])
  );
  assert_eq!(select_catalog(&groups, 3), HashSet::from(["a2"]));
}

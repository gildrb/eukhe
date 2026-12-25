use serde_json::json;

use super::*;

/// A spawn's runtime metadata reads as the node's place; the other
/// metadata keys stay out of it.
#[test]
fn spawn_metadata_reads_as_the_place() {
  let metadata = json!({
      "kind": "subagent",
      "rlmChildId": "sub-1",
      "treeRole": "left",
      "treeScope": ["crates/eukhe-tui", "docs"],
      "treePath": "L",
      "treeAllowance": 7,
  });
  assert_eq!(
    serde_json::from_value::<TreePlace>(metadata).expect("a place"),
    TreePlace {
      role: TreeRole::Left,
      scope: vec!["crates/eukhe-tui".to_string(), "docs".to_string()],
      path: "L".to_string(),
      deadline: None,
    }
  );
}

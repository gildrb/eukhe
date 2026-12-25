use std::collections::HashMap;

use eukhe_types::session::FileEntry;
use serde::Deserialize;
use serde_json::Value;

/// One wire flat node: the full entry plus its active label.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeNodeData {
  pub entry: FileEntry,
  pub label: Option<String>,
  pub label_timestamp: Option<String>,
}

/// Parse the `get_session_tree` response data into flat nodes.
pub fn parse_flat_nodes(data: &Value) -> Vec<TreeNodeData> {
  data
    .get("flatNodes")
    .and_then(Value::as_array)
    .map_or_default(|nodes| {
      nodes
        .iter()
        .filter_map(|node| {
          let entry = node.get("entry")?;
          Some(TreeNodeData {
            entry: FileEntry::deserialize(entry).ok()?,
            label: node
              .get("label")
              .and_then(Value::as_str)
              .map(str::to_string),
            label_timestamp: node
              .get("labelTimestamp")
              .and_then(Value::as_str)
              .map(str::to_string),
          })
        })
        .collect()
    })
}

/// A tree node: its data plus its children (siblings sorted by timestamp,
/// oldest first, like the TS `getTree` ordering).
///
/// The type deliberately carries no `Clone`/`Debug` derives: a session
/// tree nests one level per entry (a linear session runs tens of
/// thousands deep), and the generated per-level recursion of either
/// would overflow the runtime stack the same way a recursive build
/// does.
pub struct TreeNode {
  pub data: TreeNodeData,
  pub children: Vec<TreeNode>,
}

impl Drop for TreeNode {
  fn drop(&mut self) {
    // Teardown drains descendants through a worklist, never the call
    // stack: dropping a deep chain must not recurse per level.
    let mut rest: Vec<TreeNode> = std::mem::take(&mut self.children);
    while let Some(mut node) = rest.pop() {
      rest.append(&mut node.children);
    }
  }
}

impl TreeNode {
  #[must_use]
  pub fn id(&self) -> Option<&str> {
    self.data.entry.id()
  }

  #[must_use]
  pub fn parent_id(&self) -> Option<&str> {
    self.data.entry.parent_id()
  }

  #[must_use]
  pub fn timestamp(&self) -> &str {
    self.data.entry.timestamp()
  }
}

/// One worklist step of [`build_tree`]'s post-order walk: `Enter` pushes
/// the node's `Leave` step plus its children; `Leave` assembles the node
/// from its slot and the children built below it.
enum BuildStep {
  Enter(usize),
  Leave(usize),
}

/// Build the nested tree from flat nodes (TS
/// `buildSessionTreeFromFlatNodes`): parentless entries (or entries whose
/// parent is missing) become roots; sibling order is by timestamp, oldest
/// first (the TS `getTree` ordering).
///
/// The construction walks an explicit worklist, never the call stack
/// (TS builds "without recursively walking deep chains"): a session tree
/// nests one level per entry, and a call frame per level would overflow
/// the runtime stack on a linear session tens of thousands of entries
/// deep.
pub fn build_tree(flat: Vec<TreeNodeData>) -> Vec<TreeNode> {
  let by_id: HashMap<String, usize> = flat
    .iter()
    .enumerate()
    .filter_map(|(index, node)| node.entry.id().map(|id| (id.to_string(), index)))
    .collect();
  let mut slots: Vec<Option<TreeNode>> = flat
    .into_iter()
    .map(|data| {
      Some(TreeNode {
        data,
        children: Vec::new(),
      })
    })
    .collect();
  let child_indices: Vec<Vec<usize>> = {
    let mut lists = vec![Vec::new(); slots.len()];
    for (index, slot) in slots.iter().enumerate() {
      let parent_index = slot
        .as_ref()
        .and_then(|node| node.parent_id())
        .and_then(|id| by_id.get(id))
        .copied()
        .filter(|&parent| parent != index);
      if let Some(parent) = parent_index {
        lists[parent].push(index);
      }
    }
    lists
  };
  let roots: Vec<usize> = (0..slots.len())
    .filter(|&index| {
      slots[index]
        .as_ref()
        .and_then(|node| node.parent_id())
        .and_then(|id| by_id.get(id))
        .copied()
        .unwrap_or(index)
        == index
    })
    .collect();
  let mut built: Vec<Option<TreeNode>> = (0..slots.len()).map(|_| None).collect();
  let mut work: Vec<BuildStep> = roots.iter().rev().copied().map(BuildStep::Enter).collect();
  while let Some(step) = work.pop() {
    match step {
      BuildStep::Enter(index) => {
        work.push(BuildStep::Leave(index));
        work.extend(
          child_indices[index]
            .iter()
            .rev()
            .copied()
            .map(BuildStep::Enter),
        );
      }
      BuildStep::Leave(index) => {
        let Some(mut node) = slots[index].take() else {
          continue;
        };
        let mut children: Vec<TreeNode> = child_indices[index]
          .iter()
          .filter_map(|child| built[*child].take())
          .collect();
        children.sort_by(|a, b| a.timestamp().cmp(b.timestamp()));
        node.children = children;
        built[index] = Some(node);
      }
    }
  }
  roots
    .into_iter()
    .filter_map(|index| built[index].take())
    .collect()
}

#[cfg(test)]
#[path = "tree_nodes_tests.rs"]
mod tests;

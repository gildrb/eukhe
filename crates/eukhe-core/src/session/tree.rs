use std::collections::HashMap;

use eukhe_types::session::FileEntry;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTreeFlatNode {
  pub entry: usize,
  pub label: Option<String>,
  pub label_timestamp: Option<String>,
}

#[derive(Debug, Default)]
pub struct SessionTree {
  pub children: HashMap<Option<String>, Vec<usize>>,
  pub header: Option<usize>,
  pub labels: HashMap<String, Option<String>>,
  pub label_timestamps: HashMap<String, String>,
}

impl SessionTree {
  pub fn build(entries: &[FileEntry]) -> Self {
    let mut tree = SessionTree::default();
    for (index, entry) in entries.iter().enumerate() {
      if matches!(entry, FileEntry::Header { .. }) {
        tree.header = Some(index);
        continue;
      }
      let Some(_id) = entry.id() else {
        continue;
      };
      if let FileEntry::Label { payload, .. } = entry {
        tree
          .labels
          .insert(payload.target_id.clone(), payload.label.clone());
        let timestamp = entry.timestamp();
        if !timestamp.is_empty() {
          tree
            .label_timestamps
            .insert(payload.target_id.clone(), timestamp.to_string());
        }
      } else {
        let parent = entry.parent_id().map(str::to_string);
        tree.children.entry(parent).or_default().push(index);
      }
    }
    tree
  }

  #[must_use]
  pub fn path_to(&self, entries: &[FileEntry], leaf_id: &str) -> Vec<usize> {
    let by_id: HashMap<&str, usize> = entries
      .iter()
      .enumerate()
      .filter_map(|(index, entry)| entry.id().map(|id| (id, index)))
      .collect();
    let mut path = Vec::new();
    let mut current = by_id.get(leaf_id).copied();
    while let Some(index) = current {
      path.push(index);
      current = entries[index]
        .parent_id()
        .and_then(|parent_id| by_id.get(parent_id).copied());
    }
    path.reverse();
    path
  }

  #[must_use]
  pub fn default_leaf(&self, entries: &[FileEntry]) -> Option<String> {
    entries
      .last()
      .and_then(|entry| entry.id().map(str::to_string))
  }
}

#[must_use]
pub fn get_label(tree: &SessionTree, target_id: &str) -> Option<Option<String>> {
  tree.labels.get(target_id).cloned()
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;

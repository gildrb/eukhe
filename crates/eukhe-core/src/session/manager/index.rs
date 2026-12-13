//! The entry index: by-id map, leaf, and active labels.

use super::{FileEntry, HashMap, SessionManager};
use eukhe_types::session::LabelEntry;

fn apply_label(labels: &mut HashMap<String, String>, target_id: &str, label: Option<&str>) {
    if let Some(label) = label {
        labels.insert(target_id.to_owned(), label.to_owned());
    } else {
        labels.remove(target_id);
    }
}

impl SessionManager {
    /// Append a label change for a target entry.
    ///
    /// # Panics
    ///
    /// Asserts that the target entry exists.
    pub fn append_label_change(&mut self, target_id: &str, label: Option<&str>) -> String {
        assert!(
            self.get_entry_by_id(target_id).is_some(),
            "Entry {target_id} not found"
        );
        let base = self.next_base();
        let id = self.append_entry(FileEntry::Label {
            payload: LabelEntry {
                target_id: target_id.to_string(),
                label: label.map(str::to_string),
            },
            base,
        });
        apply_label(&mut self.labels_by_id, target_id, label);
        id
    }

    pub(super) fn build_index(&mut self) {
        self.by_id.clear();
        self.labels_by_id.clear();
        self.leaf_id = None;
        for (index, entry) in self.file_entries.iter().enumerate() {
            if matches!(entry, FileEntry::Header { .. }) {
                continue;
            }
            if let Some(id) = entry.id() {
                self.by_id.insert(id.to_string(), index);
                self.leaf_id = Some(id.to_string());
            }
            if let FileEntry::Label { payload, .. } = entry {
                apply_label(
                    &mut self.labels_by_id,
                    &payload.target_id,
                    payload.label.as_deref(),
                );
            }
        }
    }
}

//! Session chain index and child-usage replay.

use super::{EntryType, HashMap, SessionEntry, SessionFile, Value};
use crate::types::{message_role, MessageRole};

/// The latest valid aggregate replaces usage on the last assistant with
/// that id, even when the target follows the attribution in file order.
pub(super) fn fold_child_usage_attributions(entries: &mut [SessionEntry]) {
    let mut latest: HashMap<_, _> = entries.iter().filter_map(attribution).collect();
    let count = latest.len();
    let updates: Vec<_> = entries
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, entry)| is_assistant(entry))
        .filter_map(|(index, entry)| {
            latest
                .remove(entry.id.as_str())
                .map(|value| (index, value.clone()))
        })
        .take(count)
        .collect();
    for (index, usage) in updates {
        entries[index].fields["message"]["usage"] = usage;
    }
}

fn is_assistant(entry: &SessionEntry) -> bool {
    entry.type_ == EntryType::Message
        && message_role(&entry.fields["message"]) == Some(MessageRole::Assistant)
}

fn attribution(entry: &SessionEntry) -> Option<(&str, &Value)> {
    if entry.type_ != EntryType::ChildUsageAttributed {
        return None;
    }
    let target = entry.fields["targetId"].as_str()?;
    let usage = &entry.fields["aggregateUsage"];
    usage.is_object().then_some((target, usage))
}

impl SessionFile {
    pub(super) fn index_loaded(&mut self) {
        self.by_id = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, entry)| (entry.id.clone(), i))
            .collect();
        fold_child_usage_attributions(&mut self.entries);
    }

    /// In-memory fixture appends target an already indexed row.
    #[cfg(test)]
    pub(super) fn push_index(&mut self, entry: SessionEntry) {
        if let Some((target, usage)) = attribution(&entry) {
            if let Some(row) = self
                .by_id
                .get(target)
                .map(|&i| &mut self.entries[i])
                .filter(|row| is_assistant(row))
            {
                row.fields["message"]["usage"] = usage.clone();
            }
        }
        self.by_id.insert(entry.id.clone(), self.entries.len());
        self.leaf_id = Some(entry.id.clone());
        self.entries.push(entry);
    }
}

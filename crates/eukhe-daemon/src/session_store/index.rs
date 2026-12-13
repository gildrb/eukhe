//! The index concern (moved with its concern): the entry-chain index
//! maintenance - the push-side `by_id`/`leaf_id` bookkeeping and the live
//! and end-of-load child-usage attribution folds.

use super::{EntryType, HashMap, SessionEntry, SessionFile, Value};

/// `applyChildUsageAttributions` (TS `core/session-manager.ts`): fold each
/// `child_usage_attributed` entry's `aggregateUsage` into its target
/// assistant row. TS performs this fold on every session read, so the
/// daemon's usage walks — which sum assistant rows — must see the same
/// attributed aggregates the live turn did (`get_session_stats`, the
/// /context own/total split, and the top-bar cost all read folded rows).
/// The last attribution per target wins (each aggregate is cumulative),
/// and a target that never loaded stays untouched. In-memory only: the
/// file keeps the raw row plus the attribution entries, the same view the
/// TS loader serves.
pub(super) fn fold_child_usage_attributions(entries: &mut [SessionEntry]) {
    let mut assistant_rows: HashMap<&str, usize> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if entry.type_ == EntryType::Message
            && entry
                .fields
                .get("message")
                .and_then(crate::types::message_role)
                == Some(crate::types::MessageRole::Assistant)
        {
            assistant_rows.insert(entry.id.as_str(), index);
        }
    }
    let folds: Vec<_> = entries
        .iter()
        .filter_map(|entry| attribution(entry, &assistant_rows))
        .map(|(row, aggregate)| (row, aggregate.clone()))
        .collect();
    for (row, aggregate) in folds {
        assign_usage(&mut entries[row], aggregate);
    }
}

/// Live folds use the index so far, end-of-load folds the complete
/// assistant index (including forward references).
fn attribution<'a, K: std::borrow::Borrow<str> + Eq + std::hash::Hash>(
    entry: &'a SessionEntry,
    rows: &HashMap<K, usize>,
) -> Option<(usize, &'a Value)> {
    if entry.type_ != EntryType::ChildUsageAttributed {
        return None;
    }
    let target = entry.fields.get("targetId").and_then(Value::as_str)?;
    let row = *rows.get(target)?;
    // A malformed aggregate (null, a scalar) must not overwrite the
    // row's valid usage with nothing.
    let aggregate = entry
        .fields
        .get("aggregateUsage")
        .filter(|value| value.is_object())?;
    Some((row, aggregate))
}

/// TS `target.message.usage = cloneUsage(aggregate)` assigns, not
/// merges, even if a foreign row never carried a usage field.
fn assign_usage(entry: &mut SessionEntry, aggregate: Value) {
    if let Some(message) = entry
        .fields
        .get_mut("message")
        .and_then(Value::as_object_mut)
    {
        message.insert("usage".to_string(), aggregate);
    }
}

impl SessionFile {
    /// Index one entry as the new leaf. An attribution entry joining the
    /// index folds its aggregate into the target assistant row (TS
    /// `SessionManager.append_child_usage_attribution`'s live fold); the
    /// end-of-load fold re-applies idempotently (the fold SETS the
    /// aggregate) and also catches forward references in foreign files.
    pub(super) fn push_index(&mut self, entry: SessionEntry) {
        if let Some((row, aggregate)) = attribution(&entry, &self.by_id) {
            assign_usage(&mut self.entries[row], aggregate.clone());
        }
        self.by_id.insert(entry.id.clone(), self.entries.len());
        self.leaf_id = Some(entry.id.clone());
        self.entries.push(entry);
    }
}

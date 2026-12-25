use std::collections::HashMap;

use serde_json::Value;

use crate::agent_delivery::delivery_summary;
use crate::agents_view_forest::{record_parents, SelectionKey};
use crate::agents_view_state::UnifiedRecord;

/// Published with the displayed rows on every roster/catalog reconcile.
/// This retains compact action data, not raw roster or saved-history JSON.
#[derive(Default)]
pub(super) struct ActionTargets {
  summaries: Vec<Value>,
  children: Vec<bool>,
  aliases: HashMap<String, usize>,
  active: HashMap<String, usize>,
  sessions: HashMap<String, usize>,
  roster_active: HashMap<String, usize>,
}

impl ActionTargets {
  pub(super) fn build(records: &[UnifiedRecord], roster: &[Value]) -> Self {
    let mut result = Self::default();
    result.summaries.reserve(records.len());
    result.children = vec![false; records.len()];
    for (index, record) in records.iter().enumerate() {
      result.summaries.push(delivery_summary(&record.summary));
      // Action lookup historically used the first matching record. This
      // differs deliberately from the hierarchy's last-writer alias map.
      for alias in std::iter::once(&record.identity).chain(&record.aliases) {
        result.aliases.entry(alias.clone()).or_insert(index);
      }
      if let Some(active) = record
        .summary
        .get("activeSessionId")
        .and_then(Value::as_str)
      {
        result.active.entry(active.to_string()).or_insert(index);
      }
      if let Some(session) = record.summary.get("sessionId").and_then(Value::as_str) {
        result.sessions.entry(session.to_string()).or_insert(index);
      }
    }
    for parent in record_parents(records).into_iter().flatten() {
      result.children[parent] = true;
    }
    for (index, row) in roster.iter().enumerate() {
      if let Some(active) = row
        .get("summary")
        .and_then(|summary| summary.get("activeSessionId"))
        .and_then(Value::as_str)
      {
        result
          .roster_active
          .entry(active.to_string())
          .or_insert(index);
      }
    }
    result
  }

  pub(super) fn summary(&self, alias: &str) -> Option<&Value> {
    self.aliases.get(alias).map(|index| &self.summaries[*index])
  }

  pub(super) fn roster_position(&self, active: &str) -> Option<usize> {
    self.roster_active.get(active).copied()
  }

  pub(super) fn has_children(&self, key: &SelectionKey) -> bool {
    // An explicit active id must never fall back to another runtime of
    // the same durable session (the attach identity guard).
    let index = if let Some(active) = key.active_session_id.as_deref() {
      self.active.get(active)
    } else {
      key
        .session_id
        .as_deref()
        .and_then(|session| self.sessions.get(session))
    };
    index.is_some_and(|index| self.children[*index])
  }
}

use eukhe_chord::json::{from_json, to_json};
use eukhe_durable::harness::usage::add_usage;
use eukhe_durable::types::{EntryDraft, EntryId, EntryRecord};
use eukhe_types::pi_ai::{AssistantMessage, Message, Usage};
use eukhe_types::session::ChildUsageOrigin;
use serde::{Deserialize, Serialize};

pub const CHILD_USAGE_ATTRIBUTED_KIND: &str = "eukhe.child-usage-attributed";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildUsageAttributionData {
  pub target_id: EntryId,
  pub child_usage: Usage,
  pub aggregate_usage: Usage,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub origin: Option<ChildUsageOrigin>,
}

/// # Errors
pub fn attribution_draft(
  target_id: EntryId,
  child_usage: &Usage,
  aggregate_usage: &Usage,
) -> Result<EntryDraft, eukhe_chord::json::JsonError> {
  Ok(EntryDraft {
    kind: CHILD_USAGE_ATTRIBUTED_KIND.to_owned(),
    model: None,
    data: Some(to_json(&ChildUsageAttributionData {
      target_id,
      child_usage: *child_usage,
      aggregate_usage: *aggregate_usage,
      origin: None,
    })?),
    head: None,
    edits: None,
  })
}

#[must_use]
pub fn attributed_aggregate(base: &Usage, delta: &Usage, parent_context_tokens: u64) -> Usage {
  let mut aggregate = *base;
  add_usage(&mut aggregate, delta);
  aggregate.total_tokens = parent_context_tokens;
  aggregate
}

fn assistant_of(entry: &EntryRecord) -> Option<&AssistantMessage> {
  let messages = entry.model.as_ref()?;
  messages.iter().find_map(|message| {
    if let Message::Assistant(assistant) = message {
      Some(assistant)
    } else {
      None
    }
  })
}

pub(crate) fn entry_assistant_usage(entry: &EntryRecord) -> Option<Usage> {
  assistant_of(entry).map(|assistant| assistant.usage)
}

pub fn apply_child_usage_attributions(entries: &mut [EntryRecord]) {
  let mut newest: std::collections::HashMap<EntryId, Usage> = std::collections::HashMap::new();
  for entry in entries.iter() {
    if entry.kind != CHILD_USAGE_ATTRIBUTED_KIND {
      continue;
    }
    let Some(data) = entry.data.as_ref() else {
      continue;
    };
    if let Ok(attribution) = from_json::<ChildUsageAttributionData>(data) {
      newest
        .entry(attribution.target_id)
        .or_insert(attribution.aggregate_usage);
    }
  }
  if newest.is_empty() {
    return;
  }
  for entry in entries.iter_mut() {
    let Some(aggregate) = newest.get(&entry.id) else {
      continue;
    };
    let Some(messages) = entry.model.as_mut() else {
      continue;
    };
    for message in messages.iter_mut() {
      if let Message::Assistant(assistant) = message {
        assistant.usage = *aggregate;
        break;
      }
    }
  }
}

#[cfg(test)]
#[path = "rlm_usage_tests.rs"]
mod tests;

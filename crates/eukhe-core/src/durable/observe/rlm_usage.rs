use eukhe_chord::json::{from_json, to_json};
use eukhe_durable::harness::usage::add_usage;
use eukhe_durable::types::{EntryDraft, EntryId, EntryRecord};
use eukhe_types::pi_ai::{AssistantMessage, Message, Usage};
use eukhe_types::session::ChildUsageOrigin;
use serde::{Deserialize, Serialize};

/// The entry kind of one attribution row.
pub const CHILD_USAGE_ATTRIBUTED_KIND: &str = "eukhe.child-usage-attributed";

/// The data of one `eukhe.child-usage-attributed` entry: the legacy JSONL
/// row's payload over the durable entry id (a number).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildUsageAttributionData {
  /// The parent assistant entry the batch attributes to.
  pub target_id: EntryId,
  /// The usage attributed by this batch alone.
  pub child_usage: Usage,
  /// Cumulative: the target row's own usage plus every batch attributed
  /// to it; `totalTokens` stays at the row's own context size.
  pub aggregate_usage: Usage,
  /// Which parent surface the child's spend belonged to; `None` on the
  /// durable path (the child host reports one cumulative total, not
  /// per-origin batches).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub origin: Option<ChildUsageOrigin>,
}

/// The display-only entry of one attribution batch.
///
/// # Errors
///
/// The data does not serialize to JSON (never for these field types).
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

/// The cumulative aggregate after attributing `delta` onto `base` (the
/// target row's running aggregate, or its own usage before the first
/// batch): fields and cost sum, `total_tokens` stays the parent row's own
/// context size — child work affects billable totals, not the parent's
/// model-facing context.
#[must_use]
pub fn attributed_aggregate(base: &Usage, delta: &Usage, parent_context_tokens: u64) -> Usage {
  let mut aggregate = *base;
  add_usage(&mut aggregate, delta);
  aggregate.total_tokens = parent_context_tokens;
  aggregate
}

/// The first assistant message an entry contributes, when it is one (the
/// old `_findLastAssistantMessage` had no stop-reason filter).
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

/// The usage of the first assistant message an entry contributes (the
/// attribution target's own usage); `None` when the entry is not an
/// assistant row.
pub(crate) fn entry_assistant_usage(entry: &EntryRecord) -> Option<Usage> {
  assistant_of(entry).map(|assistant| assistant.usage)
}

/// The read-side fold (TS `applyChildUsageAttributions`): the newest
/// `aggregateUsage` per target replaces the target assistant entry's
/// usage; aggregates are cumulative, so they are never summed. `entries`
/// arrive in storage scan order (newest first), so the FIRST row per
/// target is its newest. Rows with undecodable data or a missing target
/// are skipped — an attribution never fails the read it rides.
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

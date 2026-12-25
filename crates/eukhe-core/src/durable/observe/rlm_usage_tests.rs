use super::*;
use eukhe_chord::json::JsonValue;
use eukhe_durable::types::ConversationId;
use eukhe_types::pi_ai::{Api, ProviderId};
use eukhe_types::pi_ai::{StopReason, UsageCost};

fn usage(input: u64, output: u64, total_tokens: u64) -> Usage {
  Usage {
    input,
    output,
    cache_read: 0,
    cache_write: 0,
    cache_write_1h: None,
    reasoning: None,
    total_tokens,
    cost: UsageCost {
      input: 0.0,
      output: 0.0,
      cache_read: 0.0,
      cache_write: 0.0,
      total: 0.0,
    },
  }
}

fn assistant_entry(id: u64, own: Usage) -> EntryRecord {
  EntryRecord {
    model: Some(vec![Message::Assistant(AssistantMessage {
      content: Vec::new(),
      api: Api::parse("faux"),
      provider: ProviderId::parse("faux"),
      model: "faux-1".into(),
      response_model: None,
      response_id: None,
      provider_thinking_level: None,
      thinking_level: None,
      diagnostics: None,
      usage: own,
      stop_reason: StopReason::Stop,
      deferred: None,
      error_message: None,
      raw_stop_reason: None,
      end_turn: None,
      timestamp: 0,
      duration_ms: None,
      timing: None,
    })]),
    data: None,
    edits: None,
    kind: "pi.message".to_owned(),
    id: EntryId::from_number(id),
    conversation_id: ConversationId::from_number(1),
    head: None,
    by_task_id: None,
  }
}

fn attribution_entry(id: u64, target: u64, aggregate: Usage) -> EntryRecord {
  let data = to_json(&ChildUsageAttributionData {
    target_id: EntryId::from_number(target),
    child_usage: usage(1, 1, 2),
    aggregate_usage: aggregate,
    origin: None,
  })
  .unwrap();
  EntryRecord {
    model: None,
    data: Some(data),
    edits: None,
    kind: CHILD_USAGE_ATTRIBUTED_KIND.to_owned(),
    id: EntryId::from_number(id),
    conversation_id: ConversationId::from_number(1),
    head: None,
    by_task_id: None,
  }
}

fn assistant_usage_of(entries: &[EntryRecord], id: u64) -> Usage {
  entries
    .iter()
    .find(|entry| entry.id == EntryId::from_number(id))
    .and_then(assistant_of)
    .unwrap()
    .usage
}

#[test]
fn aggregate_sums_fields_and_keeps_parent_context_tokens() {
  let base = usage(1_000, 200, 1_200);
  let delta = usage(100, 50, 150);
  let aggregate = attributed_aggregate(&base, &delta, 1_200);
  assert_eq!(aggregate.input, 1_100);
  assert_eq!(aggregate.output, 250);
  assert_eq!(aggregate.total_tokens, 1_200);
}

#[test]
fn fold_replaces_with_the_newest_aggregate_per_target() {
  // Storage scan order: newest first.
  let mut entries = vec![
    attribution_entry(12, 10, usage(1_500, 30, 1_000)),
    attribution_entry(11, 10, usage(1_100, 10, 1_000)),
    assistant_entry(10, usage(1_000, 0, 1_000)),
  ];
  apply_child_usage_attributions(&mut entries);
  assert_eq!(assistant_usage_of(&entries, 10), usage(1_500, 30, 1_000));
}

#[test]
fn fold_skips_undecodable_data_and_missing_targets() {
  let mut torn = attribution_entry(11, 10, usage(1, 1, 1));
  torn.data = Some(JsonValue::from("torn"));
  let mut entries = vec![
    assistant_entry(10, usage(1_000, 0, 1_000)),
    torn,
    attribution_entry(12, 999, usage(7, 7, 7)),
  ];
  apply_child_usage_attributions(&mut entries);
  assert_eq!(assistant_usage_of(&entries, 10), usage(1_000, 0, 1_000));
}

#[test]
fn draft_round_trips_the_old_row_payload() {
  let draft = attribution_draft(
    EntryId::from_number(10),
    &usage(100, 20, 120),
    &usage(1_100, 220, 1_200),
  )
  .unwrap();
  assert_eq!(draft.kind, CHILD_USAGE_ATTRIBUTED_KIND);
  assert!(draft.model.is_none());
  let data = from_json::<ChildUsageAttributionData>(draft.data.as_ref().unwrap()).unwrap();
  assert_eq!(
    data,
    ChildUsageAttributionData {
      target_id: EntryId::from_number(10),
      child_usage: usage(100, 20, 120),
      aggregate_usage: usage(1_100, 220, 1_200),
      origin: None,
    }
  );
  // The old row's camelCase wire names ride the durable entry.
  assert_eq!(
    draft.data.as_ref().unwrap()["targetId"],
    to_json(&10_u64).unwrap()
  );
  assert!(draft.data.as_ref().unwrap()["aggregateUsage"]["totalTokens"].is_number());
}

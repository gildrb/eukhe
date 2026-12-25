use super::*;

fn entry(fields: Value, id: &str) -> SessionEntry {
  SessionEntry {
    type_: fields["type"].as_str().expect("type").into(),
    id: id.to_owned(),
    parent_id: None,
    timestamp: "2024-01-01T00:00:00.000Z".to_owned(),
    fields,
  }
}

fn usage(input: u64, output: u64) -> Value {
  json!({
      "input": input, "output": output, "cacheRead": 0, "cacheWrite": 0,
      "totalTokens": input + output,
      "cost": {"input": 0.1, "output": 0.2, "cacheRead": 0, "cacheWrite": 0, "total": 0.3},
  })
}

#[test]
fn root_charges_saturate_and_keep_the_ledgers_optional_counters() {
  let mut own = empty_usage();
  own["input"] = json!(u64::MAX);
  own["reasoning"] = json!(0);
  let child = json!({"totalUsage": {"input": 1, "output": 4, "cost": {"total": 0.125}}});
  let mut expected = own.clone();
  expected["output"] = json!(4);
  expected["cost"] =
    json!({"input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.125});
  assert_eq!(tree_total(&own, &[child]), expected);
}

/// The own/total split (TS `computeOwnAndTotalUsage`): attributions
/// subtract from own usage only, matched by target across every entry.
#[test]
fn own_usage_subtracts_child_attributions() {
  let assistant = json!({
      "type": "message", "id": "m1",
      "message": {
          "role": "assistant", "content": "text",
          "usage": {
              "input": 100, "output": 10, "cacheRead": 0, "cacheWrite": 0,
              "totalTokens": 110,
              "cost": { "input": 1, "output": 2, "cacheRead": 0, "cacheWrite": 0, "total": 3 },
          },
      },
  });
  let attribution = json!({
      "type": "child_usage_attributed", "id": "a1",
      "targetId": "m1",
      "childUsage": {
          "input": 40, "output": 5, "cacheRead": 0, "cacheWrite": 0,
          "totalTokens": 45,
          "cost": { "input": 0.5, "output": 1, "cacheRead": 0, "cacheWrite": 0, "total": 1.5 },
      },
  });
  let assistant_entry = entry(assistant, "m1");
  let attribution_entry = entry(attribution, "a1");
  let entries = vec![
    assistant_entry.clone(),
    attribution_entry.clone(),
    attribution_entry.clone(),
  ];
  let branch_refs: Vec<&SessionEntry> = entries.iter().collect();
  let BranchUsage { own, total, .. } = branch_usage(&branch_refs, &entries, None);
  assert_eq!(total["input"], json!(100));
  assert_eq!(total["totalTokens"], json!(110));
  assert_eq!(own["input"], json!(20), "two attributions subtract twice");
  // Subtraction clamps at zero instead of going negative (TS
  // attribution-drift guard).
  let entries_more = vec![
    assistant_entry,
    attribution_entry.clone(),
    attribution_entry.clone(),
    attribution_entry.clone(),
    attribution_entry.clone(),
    attribution_entry,
  ];
  let branch_refs_more: Vec<&SessionEntry> = entries_more.iter().collect();
  let own = branch_usage(&branch_refs_more, &entries_more, None).own;
  assert_eq!(own["input"], json!(0));
  assert_eq!(own["cost"]["total"].as_f64(), Some(0.0));
}

/// A `branch_summary` row served by an auxiliary model (TS #2411)
/// bills on the model its entry records, not the branch timeline's
/// current model: the routed call billed at the auxiliary model's
/// rates, so its spend belongs to that model's bucket while the
/// buckets still reconcile with the plain own-usage fold (the
/// Macroscope wrong-bucket round).
#[test]
fn branch_summary_usage_bills_on_the_row_recorded_auxiliary_model() {
  let entries = vec![
    entry(
      json!({"type": "model_change", "provider": "openai", "modelId": "gpt-a"}),
      "m0",
    ),
    entry(
      json!({
          "type": "message",
          "message": {"role": "assistant", "content": "on it", "provider": "openai", "model": "gpt-a", "usage": usage(100, 10)},
      }),
      "e1",
    ),
    entry(
      json!({
          "type": "branch_summary",
          "summary": "explored",
          "usage": usage(50, 5),
          "provider": "anthropic",
          "modelId": "aux-opus-4",
      }),
      "b1",
    ),
  ];
  let branch: Vec<&SessionEntry> = entries.iter().collect();
  let breakdown = branch_usage(&branch, &entries, None)
    .by_model
    .expect("resolved");
  assert_eq!(breakdown.len(), 2);
  assert_eq!(breakdown[0]["provider"], json!("openai"));
  assert_eq!(breakdown[0]["id"], json!("gpt-a"));
  assert_eq!(breakdown[0]["ownUsage"]["totalTokens"], json!(110));
  // The auxiliary summary lands on the routed model's bucket, not
  // the timeline's current model.
  assert_eq!(breakdown[1]["provider"], json!("anthropic"));
  assert_eq!(breakdown[1]["id"], json!("aux-opus-4"));
  assert_eq!(breakdown[1]["ownUsage"]["totalTokens"], json!(55));
}

/// A windowed load (a reopened compacted session) seeds the timeline
/// with the retained-window boundary's model: retained usage rows
/// before the branch's first `model_change` still resolve a bucket and
/// the breakdown is served instead of omitted — the target case this
/// change exists for (the Bugbot windowed-omission round). The same
/// walk without a seed (a full-history foreign file without
/// `model_change` rows) keeps omitting the breakdown.
#[test]
fn window_seed_resolves_rows_before_the_first_model_change() {
  let entries = vec![
    entry(
      json!({"type": "branch_summary", "summary": "cut", "usage": usage(30, 3)}),
      "b1",
    ),
    entry(
      json!({
          "type": "message",
          "message": {"role": "assistant", "content": "resumed", "provider": "openai", "model": "gpt-a", "usage": usage(100, 10)},
      }),
      "e1",
    ),
  ];
  let branch: Vec<&SessionEntry> = entries.iter().collect();
  let seeded = branch_usage(
    &branch,
    &entries,
    Some(&("openai".to_string(), "gpt-a".to_string())),
  )
  .by_model
  .expect("the seed resolves the boundary rows");
  assert_eq!(seeded.len(), 1);
  assert_eq!(seeded[0]["provider"], json!("openai"));
  assert_eq!(seeded[0]["id"], json!("gpt-a"));
  assert_eq!(seeded[0]["ownUsage"]["totalTokens"], json!(143));
  // The unseeded walk keeps the foreign-file contract: a branch
  // whose usage rows resolve to no model omits the breakdown.
  assert_eq!(branch_usage(&branch, &entries, None).by_model, None);
}

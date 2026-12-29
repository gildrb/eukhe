use super::*;
use serde_json::json;

fn entry(overrides: &serde_json::Value) -> serde_json::Value {
  let mut base = json!({
      "id": "model-a",
      "name": "Model A",
      "api": "openai-completions",
      "provider": "openai",
      "baseUrl": "https://api.openai.com/v1",
      "reasoning": false,
      "input": ["text"],
      "cost": {"input": 1, "output": 2, "cacheRead": 0.1, "cacheWrite": 1.25},
      "contextWindow": 128_000,
      "maxTokens": 4_096,
  });
  if let (Some(target), Some(source)) = (base.as_object_mut(), overrides.as_object()) {
    for (key, value) in source {
      target.insert(key.clone(), value.clone());
    }
  }
  base
}

fn catalog(models: impl AsRef<[serde_json::Value]>) -> serde_json::Value {
  json!({"schemaVersion": 1, "models": models.as_ref()})
}

#[test]
// Golden equality is the contract: cacheWrite must round-trip the fixture's exact 1.25.
#[allow(clippy::float_cmp)]
fn parses_a_valid_entry() {
  let parsed =
    parse_model_catalog(&catalog(vec![entry(&json!({}))]), InvalidEntries::Reject).expect("valid");
  assert_eq!(parsed.models.len(), 1);
  assert_eq!(parsed.models[0].id.as_ref(), "model-a");
  assert_eq!(parsed.models[0].cost.cache_write.as_f64(), 1.25);
}

#[test]
fn unsupported_version_rejects() {
  for version in [json!(2), json!(3), json!(0)] {
    let payload = json!({"schemaVersion": version, "models": [entry(&json!({}))]});
    assert!(parse_model_catalog(&payload, InvalidEntries::Reject).is_err());
  }
  assert!(parse_model_catalog(&json!({"models": []}), InvalidEntries::Reject).is_err());
}

#[test]
fn unknown_entry_key_rejects() {
  let payload = catalog(vec![entry(&json!({"surprise": 1}))]);
  assert!(parse_model_catalog(&payload, InvalidEntries::Reject).is_err());
}

#[test]
fn headers_key_rejects_the_entry() {
  let payload = catalog(vec![
    entry(&json!({"id": "good"})),
    entry(&json!({"id": "evil", "headers": {"User-Agent": "x/1"}})),
  ]);
  assert!(parse_model_catalog(&payload, InvalidEntries::Reject).is_err());
  let parsed = parse_model_catalog(&payload, InvalidEntries::SkipInvalid).expect("kept rest");
  let ids: Vec<&str> = parsed.models.iter().map(|m| m.id.as_ref()).collect();
  assert_eq!(ids, ["good"], "the headers-carrying entry drops");
}

#[test]
fn range_violations_reject() {
  for bad in [
    json!({"contextWindow": 0}),
    json!({"maxTokens": 0}),
    json!({"contextWindow": 200_000_000}),
    json!({"cost": {"input": 2_000_000, "output": 2, "cacheRead": 0, "cacheWrite": 0}}),
    json!({"input": []}),
    json!({"input": ["text", "text", "image"]}),
    json!({"baseUrl": "x".repeat(3_000)}),
    json!({"id": ""}),
    json!({"name": "\u{7}bad"}),
    json!({"thinkingLevelMap": {"ultra": "max"}}),
    json!({"thinkingLevelMap": {"high": ""}}),
    json!({"api": ""}),
  ] {
    let payload = catalog(vec![entry(&bad)]);
    assert!(
      parse_model_catalog(&payload, InvalidEntries::Reject).is_err(),
      "expected rejection"
    );
  }
}

#[test]
fn thinking_level_map_parses_levels() {
  let payload = catalog(vec![entry(&json!({
      "reasoning": true,
      "thinkingLevelMap": {"off": null, "low": "low", "high": "high", "xhigh": "max"}
  }))]);
  let parsed = parse_model_catalog(&payload, InvalidEntries::Reject).expect("valid");
  let map = parsed.models[0].thinking_level_map.as_ref().expect("map");
  assert_eq!(map.len(), 4);
}

#[test]
fn compat_shapes_validate_per_api() {
  let good = catalog(vec![entry(&json!({
      "api": "anthropic-messages",
      "compat": {"supportsEagerToolInputStreaming": true}
  }))]);
  assert!(parse_model_catalog(&good, InvalidEntries::Reject).is_ok());
  let bad = catalog(vec![entry(&json!({
      "api": "anthropic-messages",
      "compat": {"supportsStore": true}
  }))]);
  assert!(parse_model_catalog(&bad, InvalidEntries::Reject).is_err());
}

#[test]
fn duplicates_reject_even_in_skip_mode() {
  let payload = catalog(vec![entry(&json!({})), entry(&json!({}))]);
  let err =
    parse_model_catalog(&payload, InvalidEntries::SkipInvalid).expect_err("duplicate rejected");
  assert!(err.to_string().contains("Duplicate"), "{err}");
}

#[test]
fn skip_invalid_drops_bad_entries_and_keeps_the_rest() {
  let payload = catalog(vec![
    entry(&json!({"id": "bad", "contextWindow": 0})),
    entry(&json!({"id": "good-1"})),
    entry(&json!({"id": "bad-2", "input": []})),
    entry(&json!({"id": "good-2"})),
  ]);
  let parsed = parse_model_catalog(&payload, InvalidEntries::SkipInvalid).expect("kept rest");
  let ids: Vec<&str> = parsed.models.iter().map(|m| m.id.as_ref()).collect();
  assert_eq!(ids, ["good-1", "good-2"]);
}

#[test]
fn empty_after_skipping_rejects() {
  let payload = catalog(vec![entry(&json!({"contextWindow": 0}))]);
  assert!(parse_model_catalog(&payload, InvalidEntries::SkipInvalid).is_err());
}

#[test]
fn envelope_allows_unknown_top_level_keys() {
  let mut payload = catalog(vec![entry(&json!({}))]);
  payload
    .as_object_mut()
    .unwrap()
    .insert("generatedAt".into(), json!("2026-09-21"));
  assert!(parse_model_catalog(&payload, InvalidEntries::Reject).is_ok());
}
#[test]
fn verdict_order_keeps_validation_interleaved_with_duplicate_checks() {
  let a = entry(&json!({}));
  let duplicate_then_invalid = catalog(vec![
    a.clone(),
    a.clone(),
    entry(&json!({"id": "bad", "contextWindow": 0})),
  ]);
  assert!(matches!(
    parse_model_catalog(&duplicate_then_invalid, InvalidEntries::Reject),
    Err(ModelCatalogError::DuplicateEntry { .. })
  ));
  let invalid_then_duplicate = catalog(vec![
    a.clone(),
    entry(&json!({"id": "bad", "contextWindow": 0})),
    a,
  ]);
  assert!(matches!(
    parse_model_catalog(&invalid_then_duplicate, InvalidEntries::Reject),
    Err(ModelCatalogError::InvalidEntry(_))
  ));
  let skipped_invalid = catalog(vec![
    entry(&json!({"id": "model-a", "contextWindow": 0})),
    entry(&json!({})),
  ]);
  assert_eq!(
    parse_model_catalog(&skipped_invalid, InvalidEntries::SkipInvalid)
      .expect("valid duplicate after skipped invalid")
      .models
      .len(),
    1
  );
}

#[test]
fn borrowed_entry_deserialization_preserves_schema_error_text() {
  for (candidate, expected) in [
            (json!({}), "it does not match the schema: missing field `id`"),
            (entry(&json!({"headers": {}})), "it does not match the schema: unknown field `headers`, expected one of `id`, `name`, `api`, `provider`, `baseUrl`, `reasoning`, `thinkingLevelMap`, `input`, `cost`, `contextWindow`, `maxTokens`, `featured`, `compat`"),
            (entry(&json!({"reasoning": "no"})), "it does not match the schema: invalid type: string \"no\", expected a boolean"),
        ] {
            let defect = parse_entry(&candidate).expect_err("schema defect");
            assert_eq!(defect.to_string(), expected);
        }
}

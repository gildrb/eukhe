use serde_json::json;

use super::*;

#[test]
fn thinking_level_map_has_no_required_levels() {
  let schema = thinking_level_map_schema();
  assert!(schema.json().get("required").is_none());
  assert_eq!(
    schema.json()["properties"]["off"],
    json!({ "anyOf": [{ "type": "string" }, { "type": "null" }] })
  );
}

#[test]
fn model_cost_tier_puts_threshold_first() {
  let schema = model_cost_tier_schema();
  assert_eq!(
    schema.json()["required"],
    json!([
      "inputTokensAbove",
      "input",
      "output",
      "cacheRead",
      "cacheWrite"
    ])
  );
}

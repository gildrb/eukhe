use super::*;
use serde_json::json;

#[test]
fn the_last_fenced_block_wins() {
  let answer = "first ```json\n{\"a\":1}\n``` then\n```json\n{\"a\":2}\n```";
  assert_eq!(extract_json(answer), Some(json!({"a": 2})));
  assert_eq!(
    extract_json("Result: {\"ok\": true}."),
    Some(json!({"ok": true}))
  );
  assert_eq!(extract_json("no json here"), None);
}

#[test]
fn validates_the_subset() {
  let schema = json!({
      "type": "object",
      "required": ["findings"],
      "properties": {
          "findings": {
              "type": "array",
              "items": {
                  "type": "object",
                  "required": ["severity"],
                  "properties": { "severity": { "enum": ["high", "low"] } }
              }
          }
      }
  });
  assert_eq!(
    validate(&json!({"findings": [{"severity": "high"}]}), &schema).map_err(|e| e.to_string()),
    Ok(())
  );
  assert_eq!(
    validate(&json!({"findings": [{"severity": "mid"}]}), &schema).map_err(|e| e.to_string()),
    Err("$.findings[0].severity: \"mid\" is not one of [\"high\",\"low\"]".to_owned())
  );
  assert_eq!(
    validate(&json!({}), &schema).map_err(|e| e.to_string()),
    Err("$: missing required property findings".to_owned())
  );
}

use serde_json::json;

use super::*;

#[test]
fn serializes_only_the_wire_json() {
  let schema = ToolSchema::from_typebox(
    json!({ "type": "string" }),
    json!({ "type": "string", "~kind": "String" }),
  );
  assert_eq!(
    serde_json::to_string(&schema).ok().as_deref(),
    Some(r#"{"type":"string"}"#)
  );
  assert_eq!(schema.get("type"), Some(&json!("string")));
  assert_eq!(
    schema.typebox(),
    Some(&json!({ "type": "string", "~kind": "String" }))
  );
}

#[test]
fn round_trip_drops_the_typebox_view() {
  let schema = ToolSchema::from_typebox(
    json!({ "type": "string" }),
    json!({ "type": "string", "~kind": "String" }),
  );
  let parsed: ToolSchema =
    serde_json::from_value(serde_json::to_value(&schema).unwrap_or_default()).unwrap_or_default();
  assert_eq!(parsed, ToolSchema::from(json!({ "type": "string" })));
  assert_ne!(parsed, schema);
  assert_eq!(parsed.typebox(), None);
}

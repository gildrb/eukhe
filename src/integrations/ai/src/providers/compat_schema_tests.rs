use serde_json::json;

use super::*;

#[test]
fn preserves_property_types_in_the_provider_superset() {
  let schema = provider_compat_schema();
  assert!(schema.json().get("required").is_none());
  assert_eq!(
    schema.json()["properties"]["supportsStore"]["type"],
    json!("boolean")
  );
  assert_eq!(
    schema.json()["properties"]["sessionAffinityFormat"]["anyOf"],
    json!([
        { "type": "string", "const": "openai" },
        { "type": "string", "const": "openai-nosession" },
        { "type": "string", "const": "openrouter" }
    ])
  );
}

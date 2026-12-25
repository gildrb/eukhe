use serde_json::json;

use super::*;

/// `Compile(schema).Default({})`: each top-level property's `default`.
fn default_of(schema: &TSchema, name: &str) -> Option<JsonValue> {
  schema.json()["properties"][name].get("default").cloned()
}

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

#[test]
fn preserves_api_specific_defaults() {
  let completions = openai_completions_compat_schema();
  assert_eq!(default_of(&completions, "thinkingFormat"), None);
  assert_eq!(default_of(&completions, "supportsLongCacheRetention"), None);
  assert_eq!(
    default_of(&openai_responses_compat_schema(), "supportsDeveloperRole"),
    Some(json!(true))
  );
  let anthropic = anthropic_messages_compat_schema();
  assert_eq!(default_of(&anthropic, "sendSessionAffinityHeaders"), None);
  assert_eq!(
    default_of(&anthropic, "supportsLongCacheRetention"),
    Some(json!(true))
  );
  assert_eq!(
    default_of(&bedrock_compat_schema(), "supportsStrictMode"),
    Some(json!(false))
  );
}

#[test]
fn does_not_assign_api_specific_defaults_to_the_provider_superset() {
  let schema = provider_compat_schema();
  for name in [
    "supportsDeveloperRole",
    "sendSessionAffinityHeaders",
    "supportsLongCacheRetention",
    "supportsStrictMode",
  ] {
    assert_eq!(default_of(&schema, name), None, "{name}");
  }
}

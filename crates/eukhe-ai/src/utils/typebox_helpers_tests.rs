use super::*;

#[test]
fn string_enum_without_options_is_type_and_enum() {
  let schema = string_enum(&["a", "b"], None, None);
  assert_eq!(
    serde_json::to_string(schema.json()).expect("serializes"),
    r#"{"type":"string","enum":["a","b"]}"#
  );
  assert_eq!(
    schema.typebox(),
    &json!({ "type": "string", "enum": ["a", "b"], "~unsafe": null })
  );
}

#[test]
fn string_enum_writes_description_then_default() {
  let schema = string_enum(&["a", "b"], Some("pick one"), Some("b"));
  assert_eq!(
    serde_json::to_string(schema.json()).expect("serializes"),
    r#"{"type":"string","enum":["a","b"],"description":"pick one","default":"b"}"#
  );
}

#[test]
fn string_enum_omits_empty_options() {
  assert_eq!(
    string_enum(&["a"], Some(""), Some("")).json(),
    &json!({ "type": "string", "enum": ["a"] })
  );
}

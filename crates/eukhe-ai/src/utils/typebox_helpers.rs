use eukhe_types::pi_ai::JsonObject;
use serde_json::json;

use crate::typebox::{TSchema, Type};

#[must_use]
pub fn string_enum(values: &[&str], description: Option<&str>, default: Option<&str>) -> TSchema {
  let schema: JsonObject = [
    ("type".to_owned(), json!("string")),
    ("enum".to_owned(), json!(values)),
  ]
  .into_iter()
  .chain(
    non_empty_option(description).map(|description| ("description".to_owned(), json!(description))),
  )
  .chain(non_empty_option(default).map(|default| ("default".to_owned(), json!(default))))
  .collect();
  Type::unsafe_(schema)
}

fn non_empty_option(value: Option<&str>) -> Option<&str> {
  value.filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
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
}

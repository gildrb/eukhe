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
#[path = "typebox_helpers_tests.rs"]
mod tests;

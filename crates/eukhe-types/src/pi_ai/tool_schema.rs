use std::ops::Deref;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::JsonValue;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolSchema {
  json: JsonValue,
  typebox: Option<JsonValue>,
}

impl ToolSchema {
  #[must_use]
  pub fn from_typebox(json: JsonValue, typebox: JsonValue) -> Self {
    Self {
      json,
      typebox: Some(typebox),
    }
  }

  #[must_use]
  pub fn json(&self) -> &JsonValue {
    &self.json
  }

  #[must_use]
  pub fn typebox(&self) -> Option<&JsonValue> {
    self.typebox.as_ref()
  }
}

impl Deref for ToolSchema {
  type Target = JsonValue;

  fn deref(&self) -> &JsonValue {
    &self.json
  }
}

impl From<JsonValue> for ToolSchema {
  fn from(json: JsonValue) -> Self {
    Self {
      json,
      typebox: None,
    }
  }
}

impl From<ToolSchema> for JsonValue {
  fn from(schema: ToolSchema) -> Self {
    schema.json
  }
}

impl Serialize for ToolSchema {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    self.json.serialize(serializer)
  }
}

impl<'de> Deserialize<'de> for ToolSchema {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    JsonValue::deserialize(deserializer).map(Self::from)
  }
}

#[cfg(test)]
mod tests {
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
}

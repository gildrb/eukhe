// Blob validation failures are the thrown JS `TypeError`s (`ErrorObject`);
// cold path.
#![allow(clippy::result_large_err)]

use eukhe_bend::rules::aws_text::{self, Base64};
use eukhe_types::pi_ai::{JsonObject, JsonValue};

use crate::utils::diagnostics::ErrorObject;

pub(crate) enum Shape {
  String,
  Number,
  Boolean,
  Blob,
  Document,
  List(&'static Shape),
  Map(&'static Shape),
  Struct(&'static StructShape),
  Union(&'static StructShape),
}

pub(crate) struct StructShape {
  pub(crate) name: &'static str,
  pub(crate) members: &'static [(&'static str, Shape)],
}

impl StructShape {
  pub(crate) fn member(&self, name: &str) -> Option<&'static Shape> {
    self
      .members
      .iter()
      .find(|(member, _)| *member == name)
      .map(|(_, shape)| shape)
  }

  fn present<'a>(
    &self,
    record: &'a JsonObject,
  ) -> impl Iterator<Item = (&'static str, &'static Shape, &'a JsonValue)> + 'a {
    self.members.iter().filter_map(move |(name, shape)| {
      record
        .get(*name)
        .filter(|value| !value.is_null())
        .map(|value| (*name, shape, value))
    })
  }
}

fn copy_extensions(record: &JsonObject, out: &mut JsonObject) {
  if matches!(record.get("__type"), Some(JsonValue::String(_))) {
    for (key, item) in record {
      out.entry(key.clone()).or_insert_with(|| item.clone());
    }
  }
}

pub(crate) fn serialize_struct(shape: &StructShape, union: bool, value: &JsonObject) -> JsonObject {
  let mut out = JsonObject::new();
  for (name, member, item) in shape.present(value) {
    out.insert(name.to_owned(), serialize(member, item));
  }
  if out.is_empty() && union {
    if let Some([JsonValue::String(key), items @ ..]) = value
      .get("$unknown")
      .and_then(JsonValue::as_array)
      .map(Vec::as_slice)
    {
      out.insert(
        key.clone(),
        items.first().cloned().unwrap_or(JsonValue::Null),
      );
    }
  } else {
    copy_extensions(value, &mut out);
  }
  out
}

fn serialize(shape: &Shape, value: &JsonValue) -> JsonValue {
  match (shape, value) {
    (Shape::Struct(members), JsonValue::Object(object)) => {
      JsonValue::Object(serialize_struct(members, false, object))
    }
    (Shape::Union(members), JsonValue::Object(object)) => {
      JsonValue::Object(serialize_struct(members, true, object))
    }
    (Shape::List(item_shape), JsonValue::Array(items)) => JsonValue::Array(
      items
        .iter()
        .filter(|item| !item.is_null())
        .map(|item| serialize(item_shape, item))
        .collect(),
    ),
    (Shape::Map(value_shape), JsonValue::Object(entries)) => JsonValue::Object(
      entries
        .iter()
        .filter(|(_, item)| !item.is_null())
        .map(|(key, item)| (key.clone(), serialize(value_shape, item)))
        .collect(),
    ),
    _ => value.clone(),
  }
}
/// # Errors
pub(crate) fn deserialize_struct(
  shape: &StructShape,
  union: bool,
  record: &JsonObject,
) -> Result<JsonObject, ErrorObject> {
  let mut out = JsonObject::new();
  for (name, member, item) in shape.present(record) {
    out.insert(name.to_owned(), deserialize(member, item)?);
  }
  if !union {
    copy_extensions(record, &mut out);
  } else if out.is_empty() {
    let mut unknown = record
      .iter()
      .filter(|(key, _)| *key != "__type" && shape.member(key).is_none());
    if let (Some((key, item)), None) = (unknown.next(), unknown.next()) {
      out.insert(
        "$unknown".to_owned(),
        JsonValue::Array(vec![JsonValue::String(key.clone()), item.clone()]),
      );
    }
  }
  Ok(out)
}

fn deserialize(shape: &Shape, value: &JsonValue) -> Result<JsonValue, ErrorObject> {
  Ok(match (shape, value) {
    (Shape::Struct(members), JsonValue::Object(object)) => {
      JsonValue::Object(deserialize_struct(members, false, object)?)
    }
    (Shape::Union(members), JsonValue::Object(object)) => {
      JsonValue::Object(deserialize_struct(members, true, object)?)
    }
    (Shape::List(item_shape), JsonValue::Array(items)) => JsonValue::Array(
      items
        .iter()
        .map(|item| deserialize(item_shape, item))
        .collect::<Result<_, _>>()?,
    ),
    (Shape::Map(value_shape), JsonValue::Object(entries)) => JsonValue::Object(
      entries
        .iter()
        .map(|(key, item)| Ok((key.clone(), deserialize(value_shape, item)?)))
        .collect::<Result<_, ErrorObject>>()?,
    ),
    (Shape::Blob, JsonValue::String(text)) => match aws_text::base64(text) {
      Base64::Valid => value.clone(),
      Base64::BadPadding => {
        return Err(ErrorObject::named(
          "TypeError",
          "Incorrect padding on base64 string.",
        ))
      }
      Base64::Invalid => return Err(ErrorObject::named("TypeError", "Invalid base64 string.")),
    },
    _ => value.clone(),
  })
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::super::smithy_schema::{REQUEST, STREAM_OUTPUT};
  use super::*;

  fn object(value: JsonValue) -> JsonObject {
    match value {
      JsonValue::Object(object) => object,
      other => panic!("expected an object, got {other}"),
    }
  }

  #[test]
  fn serializes_members_in_schema_order_and_drops_unknown_keys() {
    let payload = object(json!({
        "modelId": "m",
        "inferenceConfig": {},
        "messages": [{
            "content": [
                { "image": { "source": { "bytes": "AAE=" }, "format": "png" } },
                { "cachePoint": { "type": "default", "ttl": null } },
            ],
            "role": "user",
            "extra": 1,
        }],
        "system": null,
    }));
    assert_eq!(
      JsonValue::Object(serialize_struct(REQUEST, false, &payload)),
      json!({
          "messages": [{
              "role": "user",
              "content": [
                  { "image": { "format": "png", "source": { "bytes": "AAE=" } } },
                  { "cachePoint": { "type": "default" } },
              ],
          }],
          "inferenceConfig": {},
      })
    );
  }

  #[test]
  fn keeps_documents_verbatim() {
    let payload = object(json!({
        "additionalModelRequestFields": { "z": null, "a": [null, 1] },
    }));
    assert_eq!(
      JsonValue::Object(serialize_struct(REQUEST, false, &payload)),
      json!({ "additionalModelRequestFields": { "z": null, "a": [null, 1] } })
    );
  }

  #[test]
  fn deserializes_events_in_schema_order() {
    let event = object(json!({
        "contentBlockDelta": { "contentBlockIndex": 0, "delta": { "text": "hi" }, "p": "abc" },
    }));
    assert_eq!(
      deserialize_struct(STREAM_OUTPUT, true, &event).map(JsonValue::Object),
      Ok(json!({ "contentBlockDelta": { "delta": { "text": "hi" }, "contentBlockIndex": 0 } }))
    );
  }

  #[test]
  fn marks_unknown_union_members() {
    let event = object(json!({
        "contentBlockDelta": { "contentBlockIndex": 0, "delta": { "hologram": 1 } },
    }));
    assert_eq!(
      deserialize_struct(STREAM_OUTPUT, true, &event).map(JsonValue::Object),
      Ok(
        json!({ "contentBlockDelta": { "delta": { "$unknown": ["hologram", 1] }, "contentBlockIndex": 0 } })
      )
    );
  }

  #[test]
  fn validates_blobs_like_from_base64() {
    let event = object(json!({
        "contentBlockDelta": { "delta": { "reasoningContent": { "redactedContent": "AAE" } } },
    }));
    assert_eq!(
      deserialize_struct(STREAM_OUTPUT, true, &event),
      Err(ErrorObject::named(
        "TypeError",
        "Incorrect padding on base64 string."
      ))
    );
  }
}

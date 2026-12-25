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

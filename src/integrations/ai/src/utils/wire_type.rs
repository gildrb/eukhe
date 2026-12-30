use serde::de::value::{Error, StrDeserializer};
use serde::de::IntoDeserializer;
use serde::Deserialize;
use serde_json::Value as JsonValue;

pub(crate) fn wire_type<'a, T: Deserialize<'a>>(value: &'a JsonValue) -> Option<T> {
  wire_tag(value, "type")
}

pub(crate) fn wire_tag<'a, T: Deserialize<'a>>(value: &'a JsonValue, key: &str) -> Option<T> {
  value
    .get(key)
    .and_then(JsonValue::as_str)
    .and_then(parse_tag)
}

pub(crate) fn parse_tag<'a, T: Deserialize<'a>>(tag: &'a str) -> Option<T> {
  let deserializer: StrDeserializer<'a, Error> = tag.into_deserializer();
  T::deserialize(deserializer).ok()
}

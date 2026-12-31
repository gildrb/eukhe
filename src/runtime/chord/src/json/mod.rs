mod display;
mod number;
mod object;
mod serialization;
mod utf16;

use std::fmt;
use std::sync::Arc;

pub use display::{write_json, write_json_string};
pub use number::{JsonNumber, MAX_SAFE_INTEGER};
pub use object::{canonical_array_index, JsonObject};
pub use serialization::{from_json, to_json};
pub use utf16::{
  utf16_ceil_byte_offset, utf16_floor_byte_offset, utf16_len, utf16_prefix, utf16_skip,
  utf16_slice, utf16_suffix,
};

pub(crate) use display::js_string;
pub(crate) use number::write_js_number;
pub(crate) use utf16::utf16_units;

#[derive(Debug, thiserror::Error)]
pub enum JsonError {
  #[error("Value contains a non-finite number and is not strict JSON")]
  NonFinite,
  #[error("Value contains an integer beyond Number.MAX_SAFE_INTEGER and is not exact JSON")]
  UnsafeInteger,
  #[error("{0}")]
  Parse(serde_json::Error),
  #[error("{0}")]
  Serialize(String),
  #[error("{0}")]
  Deserialize(serde_json::Error),
}

#[derive(Clone, Default)]
pub enum JsonValue {
  #[default]
  Null,
  Bool(bool),
  Number(JsonNumber),
  String(Arc<str>),
  Array(Arc<Vec<JsonValue>>),
  Object(Arc<JsonObject>),
}

pub static NULL: JsonValue = JsonValue::Null;

impl JsonValue {
  /// # Errors
  pub fn parse(text: &str) -> Result<Self, JsonError> {
    serde_json::from_str(text).map_err(JsonError::Parse)
  }

  #[must_use]
  pub fn object() -> Self {
    Self::Object(Arc::new(JsonObject::new()))
  }

  #[must_use]
  pub fn array() -> Self {
    Self::Array(Arc::new(Vec::new()))
  }

  #[must_use]
  pub fn is_null(&self) -> bool {
    matches!(self, Self::Null)
  }

  #[must_use]
  pub fn is_number(&self) -> bool {
    matches!(self, Self::Number(_))
  }

  #[must_use]
  pub fn is_string(&self) -> bool {
    matches!(self, Self::String(_))
  }

  #[must_use]
  pub fn is_array(&self) -> bool {
    matches!(self, Self::Array(_))
  }

  #[must_use]
  pub fn is_object(&self) -> bool {
    matches!(self, Self::Object(_))
  }

  #[must_use]
  pub fn is_container(&self) -> bool {
    matches!(self, Self::Array(_) | Self::Object(_))
  }

  #[must_use]
  pub fn as_bool(&self) -> Option<bool> {
    if let Self::Bool(flag) = self {
      Some(*flag)
    } else {
      None
    }
  }

  #[must_use]
  pub fn as_number(&self) -> Option<JsonNumber> {
    if let Self::Number(number) = self {
      Some(*number)
    } else {
      None
    }
  }

  #[must_use]
  pub fn as_f64(&self) -> Option<f64> {
    self.as_number().map(JsonNumber::get)
  }

  #[must_use]
  pub fn as_u64(&self) -> Option<u64> {
    self.as_number().and_then(JsonNumber::as_u64)
  }

  #[must_use]
  pub fn as_i64(&self) -> Option<i64> {
    self.as_number().and_then(JsonNumber::as_i64)
  }

  #[must_use]
  pub fn as_str(&self) -> Option<&str> {
    if let Self::String(text) = self {
      Some(text)
    } else {
      None
    }
  }

  #[must_use]
  pub fn as_array(&self) -> Option<&[JsonValue]> {
    if let Self::Array(items) = self {
      Some(items)
    } else {
      None
    }
  }

  #[must_use]
  pub fn as_object(&self) -> Option<&JsonObject> {
    if let Self::Object(object) = self {
      Some(object)
    } else {
      None
    }
  }

  pub fn as_array_mut(&mut self) -> Option<&mut Vec<JsonValue>> {
    if let Self::Array(items) = self {
      Some(Arc::make_mut(items))
    } else {
      None
    }
  }

  pub fn as_object_mut(&mut self) -> Option<&mut JsonObject> {
    if let Self::Object(object) = self {
      Some(Arc::make_mut(object))
    } else {
      None
    }
  }

  #[must_use]
  pub fn get(&self, key: &str) -> Option<&JsonValue> {
    self.as_object().and_then(|object| object.get(key))
  }

  #[must_use]
  pub fn get_index(&self, index: usize) -> Option<&JsonValue> {
    self.as_array().and_then(|items| items.get(index))
  }

  #[must_use]
  pub fn strict_equals(&self, other: &JsonValue) -> bool {
    match (self, other) {
      (Self::Null, Self::Null) => true,
      (Self::Bool(left), Self::Bool(right)) => left == right,
      (Self::Number(left), Self::Number(right)) => left == right,
      (Self::String(left), Self::String(right)) => left == right,
      (Self::Array(left), Self::Array(right)) => Arc::ptr_eq(left, right),
      (Self::Object(left), Self::Object(right)) => Arc::ptr_eq(left, right),
      _ => false,
    }
  }

  pub(crate) fn container_address(&self) -> Option<usize> {
    match self {
      Self::Array(items) => Some(Arc::as_ptr(items) as usize),
      Self::Object(object) => Some(Arc::as_ptr(object).cast::<u8>() as usize),
      _ => None,
    }
  }

  #[cfg(test)]
  pub(crate) fn downgrade(&self) -> Option<WeakContainer> {
    match self {
      Self::Array(items) => Some(WeakContainer::Array(Arc::downgrade(items))),
      Self::Object(object) => Some(WeakContainer::Object(Arc::downgrade(object))),
      _ => None,
    }
  }
}

#[cfg(test)]
pub(crate) enum WeakContainer {
  Array(std::sync::Weak<Vec<JsonValue>>),
  Object(std::sync::Weak<JsonObject>),
}

#[cfg(test)]
impl WeakContainer {
  pub(crate) fn is_alive(&self) -> bool {
    match self {
      Self::Array(weak) => weak.strong_count() > 0,
      Self::Object(weak) => weak.strong_count() > 0,
    }
  }
}

impl PartialEq for JsonValue {
  fn eq(&self, other: &Self) -> bool {
    match (self, other) {
      (Self::Array(left), Self::Array(right)) => Arc::ptr_eq(left, right) || left == right,
      (Self::Object(left), Self::Object(right)) => Arc::ptr_eq(left, right) || left == right,
      _ => self.strict_equals(other),
    }
  }
}

impl fmt::Display for JsonValue {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    let mut text = String::new();
    write_json(&mut text, self);
    formatter.write_str(&text)
  }
}

impl fmt::Debug for JsonValue {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(self, formatter)
  }
}

impl std::ops::Index<&str> for JsonValue {
  type Output = JsonValue;

  fn index(&self, key: &str) -> &JsonValue {
    self.get(key).unwrap_or(&NULL)
  }
}

impl std::ops::Index<usize> for JsonValue {
  type Output = JsonValue;

  fn index(&self, index: usize) -> &JsonValue {
    self.get_index(index).unwrap_or(&NULL)
  }
}

impl From<bool> for JsonValue {
  fn from(value: bool) -> Self {
    Self::Bool(value)
  }
}

macro_rules! exact_number_from {
    ($($source:ty),*) => {$(
        impl From<$source> for JsonValue {
            fn from(value: $source) -> Self {
                Self::Number(JsonNumber::from(value))
            }
        }
    )*};
}
exact_number_from!(i8, i16, i32, u8, u16, u32);

impl From<JsonNumber> for JsonValue {
  fn from(value: JsonNumber) -> Self {
    Self::Number(value)
  }
}

impl TryFrom<f64> for JsonValue {
  type Error = JsonError;

  fn try_from(value: f64) -> Result<Self, JsonError> {
    serialization::number(value)
  }
}

macro_rules! safe_integer_try_from {
    ($($source:ty),*) => {$(
        impl TryFrom<$source> for JsonValue {
            type Error = JsonError;

            fn try_from(value: $source) -> Result<Self, JsonError> {
                to_json(&value)
            }
        }
    )*};
}
safe_integer_try_from!(i64, u64, isize, usize);

impl From<&str> for JsonValue {
  fn from(value: &str) -> Self {
    Self::String(Arc::from(value))
  }
}

impl From<String> for JsonValue {
  fn from(value: String) -> Self {
    Self::String(Arc::from(value))
  }
}

impl From<Arc<str>> for JsonValue {
  fn from(value: Arc<str>) -> Self {
    Self::String(value)
  }
}

impl From<JsonObject> for JsonValue {
  fn from(value: JsonObject) -> Self {
    Self::Object(Arc::new(value))
  }
}

impl<T: Into<JsonValue>> From<Vec<T>> for JsonValue {
  fn from(value: Vec<T>) -> Self {
    Self::Array(Arc::new(value.into_iter().map(Into::into).collect()))
  }
}

impl<T: Into<JsonValue>> From<Option<T>> for JsonValue {
  fn from(value: Option<T>) -> Self {
    value.map_or(Self::Null, Into::into)
  }
}

impl<K: Into<Arc<str>>, V: Into<JsonValue>> From<std::collections::BTreeMap<K, V>> for JsonValue {
  fn from(value: std::collections::BTreeMap<K, V>) -> Self {
    Self::Object(Arc::new(value.into_iter().collect()))
  }
}

impl<T: Into<JsonValue>> FromIterator<T> for JsonValue {
  fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
    Self::Array(Arc::new(iter.into_iter().map(Into::into).collect()))
  }
}

#[must_use]
pub fn copy_json(value: &JsonValue) -> JsonValue {
  match value {
    JsonValue::Array(items) => JsonValue::Array(Arc::new(items.iter().map(copy_json).collect())),
    JsonValue::Object(object) => JsonValue::Object(Arc::new(
      object
        .shared_iter()
        .map(|(key, value)| (Arc::clone(key), copy_json(value)))
        .collect(),
    )),
    primitive => primitive.clone(),
  }
}

#[must_use]
pub fn is_json_value(value: &serde_json::Value) -> bool {
  match value {
    serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::String(_) => true,
    serde_json::Value::Number(number) => number.as_f64().is_some_and(f64::is_finite),
    serde_json::Value::Array(items) => items.iter().all(is_json_value),
    serde_json::Value::Object(map) => map.values().all(is_json_value),
  }
}

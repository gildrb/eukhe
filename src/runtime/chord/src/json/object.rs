#![allow(clippy::double_must_use)]

use std::sync::Arc;

use indexmap::IndexMap;

use super::JsonValue;

#[must_use]
pub fn canonical_array_index(key: &str) -> Option<u32> {
  let bytes = key.as_bytes();
  if bytes.is_empty() || bytes.len() > 10 {
    return None;
  }
  if key == "0" {
    return Some(0);
  }
  if !(b'1'..=b'9').contains(&bytes[0]) {
    return None;
  }
  let mut index: u64 = 0;
  for byte in bytes {
    if !byte.is_ascii_digit() {
      return None;
    }
    index = index * 10 + u64::from(byte - b'0');
    if index >= 4_294_967_295 {
      return None;
    }
  }
  u32::try_from(index).ok()
}

#[derive(Clone, Default)]
pub struct JsonObject {
  entries: IndexMap<Arc<str>, JsonValue>,
  index_keys: usize,
}

impl JsonObject {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  #[must_use]
  pub fn with_capacity(capacity: usize) -> Self {
    Self {
      entries: IndexMap::with_capacity(capacity),
      index_keys: 0,
    }
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.entries.len()
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.entries.is_empty()
  }

  #[must_use]
  pub fn get(&self, key: &str) -> Option<&JsonValue> {
    self.entries.get(key)
  }

  pub fn get_mut(&mut self, key: &str) -> Option<&mut JsonValue> {
    self.entries.get_mut(key)
  }

  #[must_use]
  pub fn contains_key(&self, key: &str) -> bool {
    self.entries.contains_key(key)
  }

  pub fn insert(&mut self, key: impl Into<Arc<str>>, value: JsonValue) -> Option<JsonValue> {
    let key = key.into();
    if let Some(index) = canonical_array_index(&key) {
      if let Some(slot) = self.entries.get_mut(&*key) {
        return Some(std::mem::replace(slot, value));
      }
      let position = self.entries.as_slice()[..self.index_keys].partition_point(|existing, _| {
        canonical_array_index(existing).is_some_and(|other| other < index)
      });
      self.entries.shift_insert(position, key, value);
      self.index_keys += 1;
      None
    } else {
      self.entries.insert(key, value)
    }
  }

  pub fn remove(&mut self, key: &str) -> Option<JsonValue> {
    let (_, removed_key, value) = self.entries.shift_remove_full(key)?;
    if canonical_array_index(&removed_key).is_some() {
      self.index_keys -= 1;
    }
    Some(value)
  }

  #[must_use]
  pub fn keys(&self) -> impl ExactSizeIterator<Item = &str> + '_ {
    self.entries.keys().map(|key| &**key)
  }

  #[must_use]
  pub fn values(&self) -> impl ExactSizeIterator<Item = &JsonValue> + '_ {
    self.entries.values()
  }

  #[must_use]
  pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &JsonValue)> + '_ {
    self.into_iter()
  }

  pub(crate) fn shared_iter(&self) -> impl ExactSizeIterator<Item = (&Arc<str>, &JsonValue)> + '_ {
    self.entries.iter()
  }

  pub(super) fn copy_values(&self) -> Self {
    let entries = self
      .entries
      .iter()
      .map(|(key, value)| (Arc::clone(key), super::copy_json(value)))
      .collect();
    Self {
      entries,
      index_keys: self.index_keys,
    }
  }
}

impl PartialEq for JsonObject {
  fn eq(&self, other: &Self) -> bool {
    self.len() == other.len()
      && self.entries.iter().all(|(key, value)| {
        other
          .entries
          .get(key)
          .is_some_and(|candidate| candidate == value)
      })
  }
}

impl std::fmt::Debug for JsonObject {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let mut text = String::new();
    super::display::write_object(&mut text, self);
    formatter.write_str(&text)
  }
}

impl<K: Into<Arc<str>>, V: Into<JsonValue>> FromIterator<(K, V)> for JsonObject {
  fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
    let mut object = Self::new();
    for (key, value) in iter {
      object.insert(key, value.into());
    }
    object
  }
}

impl<K: Into<Arc<str>>, V: Into<JsonValue>> Extend<(K, V)> for JsonObject {
  fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, iter: I) {
    for (key, value) in iter {
      self.insert(key, value.into());
    }
  }
}

fn borrowed_entry<'a>((key, value): (&'a Arc<str>, &'a JsonValue)) -> (&'a str, &'a JsonValue) {
  (key, value)
}

impl<'a> IntoIterator for &'a JsonObject {
  type Item = (&'a str, &'a JsonValue);
  type IntoIter = std::iter::Map<
    indexmap::map::Iter<'a, Arc<str>, JsonValue>,
    fn((&'a Arc<str>, &'a JsonValue)) -> (&'a str, &'a JsonValue),
  >;

  fn into_iter(self) -> Self::IntoIter {
    self.entries.iter().map(borrowed_entry as _)
  }
}

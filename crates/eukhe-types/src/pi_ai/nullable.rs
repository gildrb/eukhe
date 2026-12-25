use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// # Errors
// serde's `with` contract passes the field by reference.
#[allow(clippy::ref_option)]
pub fn serialize<S: Serializer, T: Serialize>(
  value: &Option<Option<T>>,
  serializer: S,
) -> Result<S::Ok, S::Error> {
  match value {
    Some(Some(inner)) => inner.serialize(serializer),
    Some(None) | None => serializer.serialize_none(),
  }
}

/// # Errors
pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
  deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
  Option::<T>::deserialize(deserializer).map(Some)
}

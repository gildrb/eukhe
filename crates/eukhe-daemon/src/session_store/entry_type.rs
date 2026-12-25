use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// A session row's `type`. Tags this daemon never reads keep their text in
/// `Other`, so a row round-trips byte-identical.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryType {
  Session,
  Message,
  CustomMessage,
  Custom,
  ModelChange,
  ThinkingLevelChange,
  ServiceTierChange,
  SessionInfo,
  SessionState,
  Label,
  Compaction,
  BranchSummary,
  ChildUsageAttributed,
  Other(String),
}

type EntryConstructor = fn() -> EntryType;

impl EntryType {
  /// Every known tag and the variant it names: the one table `as_str` and
  /// `known` both read, so a tag is spelled in one place only.
  const KNOWN: [(&'static str, EntryConstructor); 13] = [
    ("session", || Self::Session),
    ("message", || Self::Message),
    ("custom_message", || Self::CustomMessage),
    ("custom", || Self::Custom),
    ("model_change", || Self::ModelChange),
    ("thinking_level_change", || Self::ThinkingLevelChange),
    ("service_tier_change", || Self::ServiceTierChange),
    ("session_info", || Self::SessionInfo),
    ("session_state", || Self::SessionState),
    ("label", || Self::Label),
    ("compaction", || Self::Compaction),
    ("branch_summary", || Self::BranchSummary),
    ("child_usage_attributed", || Self::ChildUsageAttributed),
  ];

  /// # Panics
  ///
  /// Panics when the table omits a known variant.
  #[must_use]
  pub fn as_str(&self) -> &str {
    if let Self::Other(tag) = self {
      return tag;
    }
    Self::KNOWN
      .iter()
      .find_map(|(tag, make)| (make() == *self).then_some(*tag))
      .expect("every known entry type is in the table")
  }

  /// The known tag `text` names, `None` for any other text.
  fn known(text: &str) -> Option<Self> {
    Self::KNOWN
      .iter()
      .find_map(|(tag, make)| (*tag == text).then_some(make()))
  }

  /// Entry types that represent user intent (vs daemon bookkeeping).
  #[must_use]
  pub fn is_content(&self) -> bool {
    match self {
      Self::Message
      | Self::CustomMessage
      | Self::Custom
      | Self::ModelChange
      | Self::ThinkingLevelChange
      | Self::ServiceTierChange
      | Self::SessionInfo
      | Self::Label
      | Self::Compaction
      | Self::BranchSummary => true,
      Self::Session | Self::SessionState | Self::ChildUsageAttributed | Self::Other(_) => false,
    }
  }
}

impl From<&str> for EntryType {
  fn from(text: &str) -> Self {
    Self::known(text).unwrap_or_else(|| Self::Other(text.to_owned()))
  }
}

impl From<String> for EntryType {
  fn from(text: String) -> Self {
    Self::known(&text).unwrap_or(Self::Other(text))
  }
}

impl fmt::Display for EntryType {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.as_str())
  }
}

impl Serialize for EntryType {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(self.as_str())
  }
}

struct EntryTypeVisitor;

impl Visitor<'_> for EntryTypeVisitor {
  type Value = EntryType;

  fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("an entry type string")
  }

  fn visit_str<E: de::Error>(self, text: &str) -> Result<EntryType, E> {
    Ok(EntryType::from(text))
  }

  fn visit_string<E: de::Error>(self, text: String) -> Result<EntryType, E> {
    Ok(EntryType::from(text))
  }
}

impl<'de> Deserialize<'de> for EntryType {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    deserializer.deserialize_str(EntryTypeVisitor)
  }
}

impl Default for EntryType {
  /// A row without a `type` (the usage scanner's lenient parse) reads as
  /// the empty tag, matching no known type.
  fn default() -> Self {
    Self::Other(String::new())
  }
}

#[cfg(test)]
#[path = "entry_type_tests.rs"]
mod tests;

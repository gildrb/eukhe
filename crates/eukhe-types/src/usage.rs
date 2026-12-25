use serde::Deserialize;
use serde_json::Value;

use crate::ai::StopReason;

/// The `role` of a raw message, as far as usage reading cares.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Role {
  Assistant,
  #[serde(other)]
  Other,
}

/// `message[key]` as `T`; absent or another shape is `None`.
fn field<'a, T: Deserialize<'a>>(message: &'a Value, key: &str) -> Option<T> {
  message
    .get(key)
    .and_then(|value| T::deserialize(value).ok())
}

/// `totalTokens` when positive, else the four-field sum (TS
/// `calculateContextTokens` over the raw usage object).
pub fn calculate_context_tokens(usage: &Value) -> u64 {
  usage
    .get("totalTokens")
    .and_then(Value::as_u64)
    .filter(|total| *total > 0)
    .unwrap_or_else(|| {
      ["input", "output", "cacheRead", "cacheWrite"]
        .into_iter()
        .filter_map(|field| usage.get(field).and_then(Value::as_u64))
        .fold(0, u64::saturating_add)
    })
}

/// Assistant usage that is safe to read (TS `getAssistantUsage` skips
/// aborted and error stops).
#[must_use]
pub fn valid_assistant_usage(message: &Value) -> Option<&Value> {
  if field(message, "role") != Some(Role::Assistant) {
    return None;
  }
  if let Some(StopReason::Aborted | StopReason::Error) = field(message, "stopReason") {
    return None;
  }
  message.get("usage").filter(|usage| !usage.is_null())
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;

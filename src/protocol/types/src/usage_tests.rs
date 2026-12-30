use super::*;
use serde_json::json;

#[test]
fn total_tokens_wins_when_positive() {
  assert_eq!(
    calculate_context_tokens(&json!({ "totalTokens": 42, "input": 100 })),
    42
  );
  // A zero totalTokens falls back to the four-field sum.
  assert_eq!(
    calculate_context_tokens(
      &json!({ "totalTokens": 0, "input": 10, "output": 20, "cacheRead": 5, "cacheWrite": 7 })
    ),
    42
  );
}

#[test]
fn assistant_usage_skips_aborted_and_error_stops() {
  assert_eq!(
    valid_assistant_usage(&json!({ "role": "user", "usage": { "input": 1 } })),
    None
  );
  assert_eq!(
    valid_assistant_usage(
      &json!({ "role": "assistant", "stopReason": "aborted", "usage": { "input": 1 } })
    ),
    None
  );
  assert_eq!(
    valid_assistant_usage(
      &json!({ "role": "assistant", "stopReason": "error", "usage": { "input": 1 } })
    ),
    None
  );
  let message = json!({ "role": "assistant", "usage": { "input": 3 } });
  assert_eq!(valid_assistant_usage(&message), Some(&message["usage"]));
}

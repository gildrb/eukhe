use super::*;
use serde_json::json;

#[test]
fn make_message_matches_sdk() {
  assert_eq!(
    crate::api::sdk_error::sdk_error_message(
      Some(400),
      Some(&json!({"type": "error", "error": {"message": "bad"}})),
      None
    ),
    "400 {\"type\":\"error\",\"error\":{\"message\":\"bad\"}}"
  );
  assert_eq!(
    crate::api::sdk_error::sdk_error_message(Some(400), Some(&json!({"message": "top"})), None),
    "400 top"
  );
  assert_eq!(
    crate::api::sdk_error::sdk_error_message(Some(500), None, Some("oops")),
    "500 oops"
  );
  assert_eq!(
    crate::api::sdk_error::sdk_error_message(Some(429), None, Some("")),
    "429 status code (no body)"
  );
  assert_eq!(
    crate::api::sdk_error::sdk_error_message(None, None, None),
    "(no status code or body)"
  );
}

#[test]
fn header_bag_null_removes_and_records() {
  let mut bag = HeaderBag::default();
  bag.set("X-Api-Key", Some("k"));
  bag.set("x-api-key", None);
  assert!(bag.get("x-api-key").is_none());
  assert!(bag.nulls.contains("x-api-key"));
  bag.set("Accept", Some("a"));
  bag.set("ACCEPT", Some("b"));
  assert_eq!(bag.get("accept"), Some("b"));
}

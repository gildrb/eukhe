use super::*;

#[test]
fn the_body_message_precedes_the_whole_body_and_the_caller_message() {
  assert_eq!(
    sdk_error_message(
      Some(400),
      Some(&serde_json::json!({"message": "bad"})),
      Some("x")
    ),
    "400 bad"
  );
  assert_eq!(
    sdk_error_message(Some(429), Some(&serde_json::json!({"code": 1})), None),
    r#"429 {"code":1}"#
  );
  assert_eq!(sdk_error_message(Some(500), None, Some("oops")), "500 oops");
}

#[test]
fn an_empty_or_absent_text_keeps_the_status_spelling() {
  assert_eq!(
    sdk_error_message(Some(429), None, Some("")),
    "429 status code (no body)"
  );
  assert_eq!(
    sdk_error_message(None, None, None),
    "(no status code or body)"
  );
  assert_eq!(
    sdk_error_message(Some(0), None, Some("oops")),
    "oops",
    "JavaScript's falsy zero means no status"
  );
}

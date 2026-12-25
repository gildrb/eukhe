use super::*;

#[test]
fn the_owner_extracts_from_a_refusal_line() {
  assert_eq!(
    owner_from_refusal(
      "session worker create failed: Session is already active in abc123: /s/a.jsonl"
    )
    .as_deref(),
    Some("abc123")
  );
  assert_eq!(
    owner_from_refusal("Session is already active in another process (pid 42): /s/a.jsonl")
      .as_deref(),
    Some("another process (pid 42)")
  );
}

#[test]
fn other_failures_extract_nothing() {
  assert!(owner_from_refusal("Could not check active sessions: boom").is_none());
  assert!(owner_from_refusal("Session is already active in : /s/a.jsonl").is_none());
}

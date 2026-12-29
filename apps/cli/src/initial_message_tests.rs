use super::*;

#[test]
fn combines_parts_with_blank_lines() {
  let mut messages = vec!["hello".to_string(), "world".to_string()];
  let result = build_initial_message(&mut messages, Some("file text"), Some("stdin text"));
  assert_eq!(
    result.initial_message.as_deref(),
    Some("stdin text\n\nfile text\n\nhello")
  );
  assert_eq!(messages, vec!["world"]);
}

#[test]
fn empty_when_nothing_given() {
  let mut messages: Vec<String> = vec![];
  let result = build_initial_message(&mut messages, None, None);
  assert_eq!(result.initial_message, None);
}

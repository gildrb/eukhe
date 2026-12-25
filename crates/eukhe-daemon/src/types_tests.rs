use super::*;
use serde_json::json;

#[test]
fn extracts_text_from_content_blocks() {
  let message = json!({
      "role": "user",
      "content": [{"type": "text", "text": "hello "}, {"type": "image"}, {"type": "text", "text": "world"}],
  });
  assert_eq!(message_text(&message), "hello  world");
  assert_eq!(message_role(&message), Some(MessageRole::User));
}

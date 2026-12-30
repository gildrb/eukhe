use super::*;
use eukhe_types::pi_ai::{ImageContent, TextContent, UserContentBlock};
use serde_json::json;

#[test]
fn previews_join_text_blocks() {
  let content = UserContent::Blocks(vec![
    UserContentBlock::Text(TextContent::new("look")),
    UserContentBlock::Image(ImageContent {
      data: "aGk=".to_string(),
      mime_type: "image/png".to_string(),
    }),
    UserContentBlock::Text(TextContent::new("here")),
  ]);
  assert_eq!(content_preview(&content), "look here");
  assert_eq!(content_preview(&UserContent::Text("plain".into())), "plain");
}

#[test]
fn last_assistant_text_concatenates_text_blocks() {
  let messages = vec![
    json!({ "role": "assistant", "content": [{ "type": "text", "text": "old" }] }),
    json!({ "role": "user", "content": "hi" }),
    json!({ "role": "assistant", "content": [
                { "type": "thinking", "thinking": "hm" },
                { "type": "text", "text": "a" },
                { "type": "text", "text": "b" },
            ] }),
    json!({ "role": "toolResult", "content": [] }),
  ];
  assert_eq!(last_assistant_text(&messages), Some("ab".to_string()));
  assert_eq!(last_assistant_text(&messages[1..2]), None);
}

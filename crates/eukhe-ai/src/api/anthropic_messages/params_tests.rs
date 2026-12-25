use super::*;
use eukhe_types::pi_ai::TextContent;

fn tool_result(is_error: bool) -> ToolResultMessage {
  ToolResultMessage {
    tool_call_id: "c1".to_string(),
    tool_name: "shot".to_string(),
    content: vec![
      UserContentBlock::Text(TextContent::new("failed")),
      UserContentBlock::Image(eukhe_types::pi_ai::ImageContent {
        data: "AA==".to_string(),
        mime_type: "image/png".to_string(),
      }),
    ],
    details: None,
    usage: None,
    nested_calls: None,
    is_error,
    timestamp: 1,
    duration_ms: None,
  }
}

/// Regression: an error tool result that carried an image was sent
/// with the image block, which Anthropic refuses ("all content must be
/// type `text` if `is_error` is true"); every later request of the
/// session failed the same way. Its images now go as text lines; a
/// successful result keeps them.
#[test]
fn an_error_tool_result_sends_text_only() {
  assert_eq!(
    (
      convert_tool_result(&tool_result(true)),
      convert_tool_result(&tool_result(false)),
    ),
    (
      json!({
          "type": "tool_result",
          "tool_use_id": "c1",
          "content": "failed\n[image omitted: error result]",
          "is_error": true,
      }),
      json!({
          "type": "tool_result",
          "tool_use_id": "c1",
          "content": [
              { "type": "text", "text": "failed" },
              {
                  "type": "image",
                  "source": { "type": "base64", "media_type": "image/png", "data": "AA==" },
              },
          ],
          "is_error": false,
      }),
    )
  );
}

#[test]
fn normalizes_tool_call_ids() {
  assert_eq!(normalize_tool_call_id("call|abc.def"), "call_abc_def");
  assert_eq!(normalize_tool_call_id(&"a".repeat(70)), "a".repeat(64));
  assert_eq!(normalize_tool_call_id("x😀"), "x__");
}

#[test]
fn claude_code_names() {
  assert_eq!(to_claude_code_name("todowrite"), "TodoWrite");
  assert_eq!(to_claude_code_name("custom"), "custom");
}

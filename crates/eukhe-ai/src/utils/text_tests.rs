use eukhe_types::pi_ai::{
  AssistantContentBlock, ImageContent, JsonObject, TextContent, ThinkingContent, ToolCall,
  UserContentBlock,
};

use super::*;

fn content() -> Vec<AssistantContentBlock> {
  vec![
    AssistantContentBlock::Thinking(ThinkingContent {
      thinking: "reasoning".into(),
      ..ThinkingContent::default()
    }),
    AssistantContentBlock::Text(TextContent::new("first")),
    AssistantContentBlock::ToolCall(ToolCall {
      id: "1".into(),
      name: "read".into(),
      arguments: JsonObject::new(),
      ..ToolCall::default()
    }),
    AssistantContentBlock::Text(TextContent::new("second")),
  ]
}

#[test]
fn extracts_assistant_text_blocks() {
  assert_eq!(content_text(&content(), "\n"), "first\nsecond");
}

#[test]
fn supports_custom_separators() {
  assert_eq!(content_text(&content(), ""), "firstsecond");
}

#[test]
fn passes_string_content_through() {
  assert_eq!(content_text("hello", "\n"), "hello");
}

#[test]
fn extracts_text_from_tool_result_content() {
  let tool_result_content = vec![
    UserContentBlock::Text(TextContent::new("first")),
    UserContentBlock::Image(ImageContent {
      data: "...".into(),
      mime_type: "image/png".into(),
    }),
    UserContentBlock::Text(TextContent::new("second")),
  ];
  assert_eq!(content_text(&tool_result_content, ""), "firstsecond");
}

fn sectioned(content: &str, sections: &[(&str, Option<&str>)]) -> SystemMessage {
  SystemMessage {
    content: SystemContent::Text(content.to_owned()),
    sections: Some(
      sections
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.map(str::to_owned)))
        .collect(),
    ),
    tools_added: None,
    tools_removed: None,
    timestamp: 0,
  }
}

#[test]
fn splits_the_prompt_after_the_breakpoint_section() {
  let message = sectioned(
    "",
    &[
      ("core", Some("Core.")),
      ("empty", Some("")),
      ("model", Some("Model.")),
      ("cwd", Some("Cwd.")),
      ("gone", None),
      ("date", Some("Date.")),
    ],
  );
  let whole = get_system_message_text(&message);
  assert_eq!(whole, "Core.\n\nModel.\n\nCwd.\n\nDate.");
  let split = split_system_message_text(&message, "model");
  assert_eq!(
    split,
    Some(("Core.\n\nModel.".to_owned(), "Cwd.\n\nDate.".to_owned()))
  );
  let (prefix, tail) = split.expect("split");
  assert_eq!(format!("{prefix}\n\n{tail}"), whole);
  // The content leads the prefix; a breakpoint on the last section
  // leaves no tail; an unknown one does not split.
  let message = sectioned("Base.", &[("core", Some("Core."))]);
  assert_eq!(
    split_system_message_text(&message, "core"),
    Some(("Base.\n\nCore.".to_owned(), String::new()))
  );
  assert_eq!(split_system_message_text(&message, "other"), None);
}

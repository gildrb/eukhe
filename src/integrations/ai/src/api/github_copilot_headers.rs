use eukhe_types::pi_ai::{IndexMap, Message, UserContent, UserContentBlock};

#[must_use]
pub fn infer_copilot_initiator(messages: &[Message]) -> &'static str {
  if messages
    .last()
    .is_some_and(|last| !matches!(last, Message::User(_)))
  {
    "agent"
  } else {
    "user"
  }
}

fn has_image(blocks: &[UserContentBlock]) -> bool {
  blocks
    .iter()
    .any(|block| matches!(block, UserContentBlock::Image(_)))
}

#[must_use]
pub fn has_copilot_vision_input(messages: &[Message]) -> bool {
  messages.iter().any(|message| match message {
    Message::User(user) => match &user.content {
      UserContent::Blocks(blocks) => has_image(blocks),
      UserContent::Text(_) => false,
    },
    Message::ToolResult(result) => has_image(&result.content),
    Message::System(_) | Message::Assistant(_) => false,
  })
}

#[must_use]
pub fn build_copilot_dynamic_headers(
  messages: &[Message],
  has_images: bool,
) -> IndexMap<String, String> {
  let mut headers = IndexMap::new();
  headers.insert(
    "X-Initiator".to_owned(),
    infer_copilot_initiator(messages).to_owned(),
  );
  headers.insert("Openai-Intent".to_owned(), "conversation-edits".to_owned());
  if has_images {
    headers.insert("Copilot-Vision-Request".to_owned(), "true".to_owned());
  }
  headers
}

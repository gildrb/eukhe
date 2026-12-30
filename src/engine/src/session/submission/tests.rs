use super::*;

#[test]
fn image_prompts_carry_the_text_then_the_images() {
  assert_eq!(
    user_content("plain", Vec::new()),
    UserContent::Blocks(vec![UserContentBlock::Text(
      eukhe_types::pi_ai::TextContent::new("plain")
    )])
  );
  let image = ImageContent {
    data: "aGk=".to_owned(),
    mime_type: "image/png".to_owned(),
  };
  assert_eq!(
    user_content("look", vec![image.clone()]),
    UserContent::Blocks(vec![
      UserContentBlock::Text(eukhe_types::pi_ai::TextContent::new("look")),
      UserContentBlock::Image(image),
    ])
  );
}

#[test]
fn hosted_commands_require_plain_text_and_a_complete_toggle() {
  use super::hosted::{HostedMessage, PromptDisposition};

  let disposition = |text, images, custom| {
    HostedMessage::new(text, images)
      .map(|message| PromptDisposition::classify(&message, custom, None))
  };
  let images = [ImageContent {
    data: "aGk=".to_owned(),
    mime_type: "image/png".to_owned(),
  }];
  assert!(disposition("", &[], false).is_none());
  assert!(matches!(
    disposition(" /budget  on ", &[], false),
    Some(PromptDisposition::BudgetLimits(true))
  ));
  for (text, images, custom) in [
    ("", images.as_slice(), false),
    ("/budget off", images.as_slice(), false),
    ("/budget on please", &[], false),
    ("/compact", &[], true),
  ] {
    assert!(matches!(
      disposition(text, images, custom),
      Some(PromptDisposition::Input(WhenBusy::FollowUp))
    ));
  }
}

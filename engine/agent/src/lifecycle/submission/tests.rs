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

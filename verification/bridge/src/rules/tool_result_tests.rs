use super::*;

/// The table comes from the compiled core: an error result sends its
/// text as it is and each image as the omitted line, in order; a
/// successful result keeps every block; an empty result sends nothing.
#[test]
fn the_core_sends_an_error_result_as_text_only() {
  let line = || Sent::Line("[image omitted: error result]".to_owned());
  assert_eq!(
    [
      sent(true, &[Block::Text, Block::Image]),
      sent(true, &[Block::Image, Block::Text, Block::Image]),
      sent(true, &[Block::Text, Block::Text]),
      sent(false, &[Block::Text, Block::Image]),
      sent(false, &[Block::Image]),
      sent(true, &[]),
    ],
    [
      vec![Sent::Keep, line()],
      vec![line(), Sent::Keep, line()],
      vec![Sent::Keep, Sent::Keep],
      vec![Sent::Keep, Sent::Keep],
      vec![Sent::Keep],
      vec![],
    ]
  );
}

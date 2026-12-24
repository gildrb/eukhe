use std::borrow::Cow;

use eukhe_bend::rules::tool_result::{self, Block, Sent};
use eukhe_types::pi_ai::{TextContent, UserContentBlock};

/// The blocks a tool result with `content` sends, in order: a block kept
/// is borrowed, a block sent as a line is a new text block.
pub(crate) fn sent_blocks(
  content: &[UserContentBlock],
  is_error: bool,
) -> Vec<Cow<'_, UserContentBlock>> {
  let kinds: Vec<Block> = content
    .iter()
    .map(|block| match block {
      UserContentBlock::Text(_) => Block::Text,
      UserContentBlock::Image(_) => Block::Image,
    })
    .collect();
  // One answer per block: the rule refuses a reply of another count.
  content
    .iter()
    .zip(tool_result::sent(is_error, &kinds))
    .map(|(block, sent)| match sent {
      Sent::Keep => Cow::Borrowed(block),
      Sent::Line(line) => Cow::Owned(UserContentBlock::Text(TextContent::new(line))),
    })
    .collect()
}

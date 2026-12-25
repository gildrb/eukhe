use crate::wire::Writer;
use crate::Entry;

/// What a block of a tool result's content is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
  Text,
  Image,
}

/// How one block of a tool result is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sent {
  /// As it is.
  Keep,
  /// As a text block holding this line.
  Line(String),
}

/// How each block of a tool result's content is sent, one answer per block
/// of `blocks`, in order: `is_error` is the result's error flag.
#[must_use]
pub fn sent(is_error: bool, blocks: &[Block]) -> Vec<Sent> {
  let mut request = Writer::new();
  request.bool(is_error).count(blocks.len());
  for block in blocks {
    request.bool(match block {
      Block::Text => false,
      Block::Image => true,
    });
  }
  Entry::ToolResult.evaluate(&mut request, |reader| {
    reader.one_per(blocks.len(), "one answer per block", |reader| {
      // tag_of refuses a tag past 1: 0 keeps the block, 1 holds a line.
      Ok(if reader.tag_of(2, "a block's answer")? == 0 {
        Sent::Keep
      } else {
        Sent::Line(reader.str()?.to_owned())
      })
    })
  })
}

#[cfg(test)]
#[path = "tool_result_tests.rs"]
mod tests;

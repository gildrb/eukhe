use crate::wire::Writer;
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
  Text,
  Image,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sent {
  Keep,
  Line(String),
}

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

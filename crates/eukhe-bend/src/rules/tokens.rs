use crate::wire::Writer;
use crate::Entry;

/// A generated block of `tokens.stylex.ts`: the object it fills, and its
/// lines in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
  pub name: String,
  pub lines: Vec<String>,
}

/// The generated blocks, in file order.
#[must_use]
pub fn blocks() -> Vec<Block> {
  Entry::Tokens.evaluate(Writer::new().tag(0), |reader| {
    reader.list(|reader| {
      Ok(Block {
        name: crate::wire::read_string(reader)?,
        lines: reader.list(crate::wire::read_string)?,
      })
    })
  })
}

#[cfg(test)]
#[path = "tokens_tests.rs"]
mod tests;

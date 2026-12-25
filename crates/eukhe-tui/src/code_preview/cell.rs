use super::shapes::PreviewShape;
use crate::text_shapes::TextShape;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedIpythonBashCell {
  pub body: String,
}

/// Detect an `%%bash` cell magic (after blank lines) and return the cell
/// body that follows its line.
#[must_use]
pub fn parse_ipython_bash_cell(code: &str) -> Option<ParsedIpythonBashCell> {
  let magic = PreviewShape::BashMagic.find(code)?;
  Some(ParsedIpythonBashCell {
    body: code[magic.end()..].to_string(),
  })
}

#[cfg(test)]
#[path = "cell_tests.rs"]
mod tests;

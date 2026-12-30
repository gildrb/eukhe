use super::shapes::PreviewShape;
use crate::render::text_shapes::TextShape;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedIpythonBashCell {
  pub body: String,
}

#[must_use]
pub fn parse_ipython_bash_cell(code: &str) -> Option<ParsedIpythonBashCell> {
  let magic = PreviewShape::BashMagic.find(code)?;
  Some(ParsedIpythonBashCell {
    body: code[magic.end()..].to_string(),
  })
}

#[cfg(test)]
mod tests;

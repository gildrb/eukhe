use crate::wire::Writer;
use crate::{Entry, Error};

/// # Errors
pub fn identifier(name: &str) -> Result<String, Error> {
  let mut request = Writer::new();
  request.tag(0).str(name);
  Entry::CodemodeId.query(&mut request, crate::wire::read_string)
}

/// # Errors
pub fn is_identifier(text: &str) -> Result<bool, Error> {
  let mut request = Writer::new();
  request.tag(1).str(text);
  Entry::CodemodeId.query(&mut request, crate::wire::read_bool)
}

#[cfg(test)]
#[path = "codemode_id_tests.rs"]
mod tests;

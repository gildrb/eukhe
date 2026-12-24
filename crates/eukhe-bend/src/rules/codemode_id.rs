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
mod tests {
  use super::{identifier, is_identifier};

  #[test]
  fn the_codec_carries_each_question_through_the_core() {
    assert_eq!(identifier("1st.tool😀").unwrap(), "_st_tool_");
    assert_eq!(identifier("").unwrap(), "_");
    assert!(is_identifier("$x_1").unwrap());
    assert!(!is_identifier("my-tool").unwrap());
  }
}

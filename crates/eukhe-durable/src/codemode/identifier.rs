use eukhe_bend::rules::codemode_id;
use eukhe_bend::{expect_core, Entry};

/// # Panics
#[must_use]
pub fn to_codemode_identifier(name: &str) -> String {
  expect_core(Entry::CodemodeId, codemode_id::identifier(name))
}

/// # Panics
pub(crate) fn is_codemode_identifier(text: &str) -> bool {
  expect_core(Entry::CodemodeId, codemode_id::is_identifier(text))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reaches_the_core() {
    assert_eq!(to_codemode_identifier("my-tool"), "my_tool");
    assert!(is_codemode_identifier("tools"));
  }
}

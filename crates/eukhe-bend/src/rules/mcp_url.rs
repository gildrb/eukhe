use crate::wire::Writer;
use crate::{Entry, Error};

/// # Errors
pub fn literal_private_or_loopback(host: &str) -> Result<bool, Error> {
  Entry::McpUrl.query(Writer::new().str(host), crate::wire::read_bool)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_core_refuses_literal_private_hosts() {
    let verdicts = ["127.0.0.1", "[::ffff:7f00:1]", "mcp.linear.app"]
      .map(|host| literal_private_or_loopback(host).expect("the core answers"));
    assert_eq!(verdicts, [true, true, false]);
  }
}

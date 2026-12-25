use crate::wire::Writer;
use crate::{Entry, Error};

/// # Errors
pub fn literal_private_or_loopback(host: &str) -> Result<bool, Error> {
  Entry::McpUrl.query(Writer::new().str(host), crate::wire::read_bool)
}

#[cfg(test)]
#[path = "mcp_url_tests.rs"]
mod tests;

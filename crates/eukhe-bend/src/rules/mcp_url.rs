use crate::wire::Writer;
use crate::{Entry, Error};

/// Whether `host` is refused as an endpoint: `localhost` or a name ending
/// `.localhost`; an IPv4 quad in `0/8`, `10/8`, `127/8`, `169.254/16`,
/// `172.16/12` or `192.168/16`, or with a part past 255; an IPv6 address
/// that is malformed, `::`, `::1`, IPv4-mapped to a refused quad, in
/// `fe80::/10` or `fc00::/7`.
///
/// # Errors
///
/// A host past the wire's string bound, or a compiled-core failure.
pub fn literal_private_or_loopback(host: &str) -> Result<bool, Error> {
  Entry::McpUrl.query(Writer::new().str(host), crate::wire::read_bool)
}

#[cfg(test)]
#[path = "mcp_url_tests.rs"]
mod tests;

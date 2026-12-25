use super::*;

/// Regression: an IPv4-mapped loopback endpoint is refused. The url
/// crate spells `[::ffff:127.0.0.1]` as `[::ffff:7f00:1]`, which the
/// Rust check passed (its mapped test could never hold); the compiled
/// core (`laws/mcp_url.bend`) refuses it, like the plain loopback, and
/// a public host passes.
#[test]
fn mapped_loopback_endpoints_are_refused() {
  let check = |url: &str| {
    require_https_url("svc", "url", url)
      .map(str::to_owned)
      .map_err(|error| error.to_string())
  };
  let refused = "catalog entry svc: url must not be a literal loopback, private, link-local or unspecified endpoint".to_string();
  assert_eq!(
    [
      check("https://[::ffff:127.0.0.1]/mcp"),
      check("https://127.0.0.1/mcp"),
      check("https://mcp.linear.app/mcp"),
    ],
    [
      Err(refused.clone()),
      Err(refused),
      Ok("https://mcp.linear.app/mcp".to_string()),
    ]
  );
}

/// A long id whose 64th byte falls inside a multi-byte char truncates
/// at the char boundary instead of panicking.
#[test]
fn safe_entry_id_cuts_long_ids_on_a_char_boundary() {
  let id = format!("{}{}", "a".repeat(63), "\u{e9}".repeat(4));
  assert_eq!(safe_entry_id(&id), format!("{}...", "a".repeat(63)));
}

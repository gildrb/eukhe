use super::*;

#[test]
fn an_unavailable_tool_names_the_closest_offered_tools() {
  let message =
    |name: &str, offered: &[&str]| tool_unavailable_message(name, offered.iter().copied());
  assert_eq!(
    message("ghost", &["echo", "read"]),
    "Tool ghost is not available"
  );
  assert_eq!(
    message("Raed", &["grep", "read", "edit", "read"]),
    "Tool Raed is not available. Did you mean read?"
  );
  assert_eq!(
    message(
      "server__read",
      &["mcp__server_x9__read", "grep", "mcp__other__read"]
    ),
    "Tool server__read is not available. Closest available: mcp__other__read, mcp__server_x9__read"
  );
  assert_eq!(
    message(
      "x_find",
      &["d_find", "find_x", "c_find", "a_find", "b_find", "fnd"]
    ),
    "Tool x_find is not available. Closest available: a_find, b_find, c_find"
  );
  assert_eq!(
    message("lsp_ref", &["lsp_refs", "ast_ref"]),
    "Tool lsp_ref is not available. Closest available: lsp_refs, ast_ref"
  );
}

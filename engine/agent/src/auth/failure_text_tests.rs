use super::*;

#[test]
fn the_snippet_is_one_bounded_line() {
  assert_eq!(response_snippet("  no\n grant \t here "), "no grant here");
  assert_eq!(response_snippet(" \n "), "(empty body)");
  let long = "x".repeat(MAX_SNIPPET_CHARS + 50);
  assert_eq!(
    response_snippet(&long),
    format!("{}...", "x".repeat(MAX_SNIPPET_CHARS))
  );
  let exact = "y".repeat(MAX_SNIPPET_CHARS);
  assert_eq!(response_snippet(&exact), exact);
}

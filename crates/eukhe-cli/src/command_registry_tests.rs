use super::*;

#[test]
fn suggestion_thresholds() {
  assert_eq!(
    find_command_suggestion("schedul", &["schedule", "list"]),
    Some("schedule")
  );
  // Two-character tolerance would let "tmp" masquerade as "mcp", so
  // short tokens allow a single-character typo only.
  assert_eq!(find_command_suggestion("tmp", &["mcp"]), None);
  assert_eq!(find_command_suggestion("bogus", &["list"]), None);
}

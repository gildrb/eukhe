use super::*;

#[test]
fn strip_and_summarize() {
  let text = "Traceback (most recent call last):\n  File \"x.py\", line 1\nValueError: boom";
  assert_eq!(summarize_error_details(text), "ValueError: boom");
  assert!(should_collapse_error_details(text));
  assert!(!should_collapse_error_details("single line"));
  assert_eq!(normalize_error_details("a\r\nb\u{1b}[31m"), "a\nb");
  assert_eq!(
    strip_ansi("\u{1b}]8;;http://x\u{1b}\\link\u{1b}]8;;\u{1b}\\"),
    "link"
  );
}

#[test]
fn inline_login_recovery_merges_suffix_terminated_errors() {
  // The exact daemon wording.
  assert_eq!(
            format_inline_login_recovery_message(
                "OAuth token refresh failed for \"local-inference\": invalid_grant\n\nThe stored login expired and its refresh failed."
            )
            .as_deref(),
            Some(
                "OAuth token refresh failed for \"local-inference\": invalid_grant - The stored login expired and its refresh failed."
            )
        );
  // The base is suffix-stripped and end-trimmed; ANSI and CRLF
  // normalize away first (`normalizeErrorDetails`).
  assert_eq!(
    format_inline_login_recovery_message(
      "Auth failed. \r\n\r\nThe stored login expired and its refresh failed.\u{1b}[0m"
    )
    .as_deref(),
    Some("Auth failed. - The stored login expired and its refresh failed.")
  );
}

#[test]
fn inline_login_recovery_keeps_the_normal_error_paths() {
  // No suffix at all.
  assert_eq!(
    format_inline_login_recovery_message("Authentication failed for \"local-inference\"."),
    None
  );
  // Suffix not at the end.
  assert_eq!(
    format_inline_login_recovery_message(
      "Auth failed.\n\nThe stored login expired and its refresh failed.\nProvider degraded."
    ),
    None
  );
  // Bare report without the blank-line separator.
  assert_eq!(
    format_inline_login_recovery_message("The stored login expired and its refresh failed."),
    None
  );
  // Empty base: the report alone stays collapsible.
  assert_eq!(
    format_inline_login_recovery_message("\n\nThe stored login expired and its refresh failed."),
    None
  );
  // Multi-line base falls back to the collapsible path.
  assert_eq!(
    format_inline_login_recovery_message(
      "Auth failed\nfor provider.\n\nThe stored login expired and its refresh failed."
    ),
    None
  );
}

#[test]
fn unrelated_failures_do_not_imply_a_fallback_or_login_outcome() {
  for error in [
    "Error: 529 overloaded",
    "Tool exited with code 1",
    "Error: 503 credential validation failed",
    "401 credential validation failed for account 502",
    "No API key for provider: ",
    "Auth failed.\n\nThe stored login expired and its refresh failed.",
    "No API key for provider: demo. Fix: run eukhe and type /login demo",
  ] {
    assert_eq!(failure_report(error), None, "{error}");
  }
}

#[test]
fn only_scheduled_parks_report_automatic_resumption() {
  let parked = |wake| {
    failure_report(&format!(
      "Session parked until 2026-10-23T14:05:00.000Z {wake} (retry.provider.waitForUsage.pauseUntilReset): 429 rate limit"
    ))
  };
  assert!(parked("and will resume automatically").is_some());
  assert_eq!(
    parked("and stays parked: no scheduler runs here to wake it"),
    None
  );
}

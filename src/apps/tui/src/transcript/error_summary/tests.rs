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

/// The row reports how the turn ended and never asks the user for a
/// step: a missing key names its provider; a provider that failed to
/// check the login says whose fault it is; a park goes on by itself;
/// any other failure had no configured model to take the turn; an
/// error carrying the expired-login report or the end report of a run
/// with no usable login gets none.
#[test]
fn failure_report_says_how_the_turn_ended() {
  let reports = [
            failure_report("Error: No API key for provider: cloudflare-ai-gateway", None),
            failure_report(
                "! Error: Retry failed after 2 attempts: No API key for provider: anthropic.",
                None,
            ),
            failure_report("Error: 529 overloaded", None),
            // The owner's row: the provider's login check failed on its side.
            failure_report(
                "! Error: Retry failed after 3 attempts: 503 credential validation failed",
                Some("Anthropic"),
            ),
            failure_report("Error: 503 credential validation failed", None),
            // A 4xx that names credentials is no fault of the provider.
            failure_report("Error: 401 credential validation failed", Some("Anthropic")),
            failure_report(
                "Provider requested a 172800s wait before retrying (above retry.provider.maxRetryDelayMs=15000ms). Session parked until 2026-10-23T14:05:00.000Z and will resume automatically (retry.provider.waitForUsage.pauseUntilReset): 429 rate limit",
                None,
            ),
            failure_report(
                "Auth failed.\n\nThe stored login expired and its refresh failed.",
                None,
            ),
            failure_report(
                "The run ended: anthropic has no usable login (OAuth refresh failed for anthropic: 400), and no other signed-in provider can take the run. Fix: run eukhe and type /login anthropic",
                None,
            ),
        ];
  assert_eq!(
    reports,
    [
      Some(
        "cloudflare-ai-gateway has no credentials, and no other configured model took the turn."
          .to_string()
      ),
      Some(
        "anthropic has no credentials, and no other configured model took the turn.".to_string()
      ),
      Some("No other configured model took the turn.".to_string()),
      Some("Anthropic could not check the login: a fault on its side.".to_string()),
      Some("The provider could not check the login: a fault on its side.".to_string()),
      Some("No other configured model took the turn.".to_string()),
      Some("The turn goes on by itself at the reset.".to_string()),
      None,
      None,
    ]
  );
}

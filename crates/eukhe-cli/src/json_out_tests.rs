use super::*;

/// Every failure class the one-line `--json` error document names,
/// from the failure the two reporting commands (the daemon client and
/// the read commands) can produce: a usage error with and without an
/// unknown-command message, a timeout, a failed or closed daemon
/// connection, and an operational failure.
#[test]
fn json_error_reason_covers_every_failure_class() {
  let usage = |message: &str| {
    let error = crate::public_command::usage_error(message);
    json_error_reason(&error, message)
  };
  assert_eq!(usage("Unknown daemon command: nope"), "unknown_command");
  assert_eq!(usage("Missing agent id or name"), "invalid_arguments");
  let timed_out =
    anyhow::anyhow!("Timed out after 30s waiting for the Eukhe daemon response to \"list\".");
  assert_eq!(
    json_error_reason(&timed_out, &timed_out.to_string()),
    "timeout"
  );
  let connect =
    anyhow::anyhow!("Failed to connect to the Eukhe daemon: connect ENOENT /s. Socket: /s.");
  assert_eq!(
    json_error_reason(&connect, &connect.to_string()),
    "network_error"
  );
  let closed = anyhow::anyhow!("Connection to the Eukhe daemon closed. Socket: /s.");
  assert_eq!(
    json_error_reason(&closed, &closed.to_string()),
    "network_error"
  );
  let operational = anyhow::anyhow!("Daemon returned an invalid list response");
  assert_eq!(
    json_error_reason(&operational, &operational.to_string()),
    "api_error"
  );
  let daemon_usage_text = "Unknown state operand: --bogus";
  assert_eq!(
    json_error_reason(&anyhow::anyhow!(daemon_usage_text), daemon_usage_text),
    "api_error"
  );
  let daemon_usage_text = "invalid cursor: x";
  assert_eq!(
    json_error_reason(&anyhow::anyhow!(daemon_usage_text), daemon_usage_text),
    "api_error"
  );
}

/// Both reporting commands reach the same document: the JSON half
/// carries the classified reason, and the human half is the `Error:`
/// line the two surfaces printed before (its text is the failure's).
#[test]
fn report_failure_prints_the_document_or_the_error_line() {
  let error = crate::public_command::usage_error("Missing agent id or name");
  assert_eq!(
            json_error_line(
                "error",
                json_error_reason(&error, &error.to_string()),
                &error.to_string()
            ),
            "{\"status\":\"error\",\"reason\":\"invalid_arguments\",\"message\":\"Missing agent id or name\"}"
        );
}

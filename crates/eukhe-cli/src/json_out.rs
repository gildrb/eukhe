//! JSON output: the machine format is a contract. A `--json` result is one
//! document on stdout — pretty-printed on a terminal, compact single-line
//! when stdout is piped — and a `--json` failure is one single-line error
//! document on stderr with stdout left empty. Serialization never passes
//! silently: an error comes back to the caller, which prints it and fails.

use std::io::IsTerminal as _;

/// The output format an invocation selected: the human form, or the one
/// JSON document the machine format promises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// The human text form.
    Text,
    /// One JSON document on stdout (pretty on a terminal, compact when
    /// piped).
    Json,
}

impl Format {
    /// The format a `--json` flag selects: the flag picks [`Format::Json`],
    /// its absence [`Format::Text`].
    pub(crate) fn of(json: bool) -> Self {
        if json {
            Self::Json
        } else {
            Self::Text
        }
    }
}

/// Serialize `value` for stdout: pretty 2-space JSON on a TTY, compact
/// single-line JSON otherwise. A serialization failure is an operational
/// error, the kind the command's own `Error:` line reports.
pub(crate) fn json_document<T: serde::Serialize>(value: &T) -> anyhow::Result<String> {
    if std::io::stdout().is_terminal() {
        serde_json::to_string_pretty(value).map_err(anyhow::Error::msg)
    } else {
        json_line(value)
    }
}

/// Print one JSON document on stdout (the `--json` result contract).
///
/// # Errors
///
/// The document does not serialize (a contract bug, reported to the caller).
pub(crate) fn print_json_document<T: serde::Serialize>(value: &T) -> anyhow::Result<()> {
    println!("{}", json_document(value)?);
    Ok(())
}

/// A JSON document that is the command's final output.
pub(crate) fn print_result<T: serde::Serialize>(value: &T) -> i32 {
    crate::public_command::finish(print_json_document(value))
}

/// Print one compact JSON object as one stdout line: the jsonl contract.
/// Every line parses alone, a TTY gets the same lines as a pipe, and
/// serialization never passes silently.
///
/// # Errors
///
/// The value does not serialize (a contract bug, reported to the caller).
pub(crate) fn print_json_line<T: serde::Serialize>(value: &T) -> anyhow::Result<()> {
    println!("{}", json_line(value)?);
    Ok(())
}

/// Serialize `value` as one compact jsonl line without printing it.
///
/// # Errors
///
/// The value does not serialize (a contract bug, reported to the caller).
pub(crate) fn json_line<T: serde::Serialize>(value: &T) -> anyhow::Result<String> {
    serde_json::to_string(value).map_err(anyhow::Error::msg)
}

/// The single-line JSON error document a `--json` run prints on stderr
/// when it fails: `status` (`error` or `action_required` when only a
/// human step is missing), a stable `snake_case` `reason`, and the human
/// headline in `message`.
pub(crate) fn json_error_line(status: &str, reason: &str, message: &str) -> String {
    serde_json::json!({
        "status": status,
        "reason": reason,
        "message": message,
    })
    .to_string()
}

/// Print the JSON error document for a `--json` failure.
pub(crate) fn print_json_error(status: &str, reason: &str, message: &str) {
    eprintln!("{}", json_error_line(status, reason, message));
}

/// The stable machine `reason` of a `--json` failure document, from the
/// failure's own error: a [`UsageError`]-carried chain is
/// `invalid_arguments` (with `unknown_command` when its message starts
/// with `Unknown`), a daemon connection timeout is `timeout`, a failed or
/// closed daemon connection is `network_error`, and every other failure
/// (including a daemon-command argument error whose message does not name
/// an unknown command) is `api_error`.
///
/// [`UsageError`]: crate::public_command::UsageError
pub(crate) fn json_error_reason(error: &anyhow::Error, message: &str) -> &'static str {
    if error
        .downcast_ref::<crate::public_command::UsageError>()
        .is_some()
    {
        if message.starts_with("Unknown") {
            "unknown_command"
        } else {
            "invalid_arguments"
        }
    } else if message.starts_with("Timed out") {
        "timeout"
    } else if message.starts_with("Failed to connect")
        || message.starts_with("Connection to the Eukhe daemon closed")
    {
        "network_error"
    } else {
        "api_error"
    }
}

/// The error report one failed run prints for its own surface: the
/// one-line JSON error document on stderr for a `--json` run (`json`
/// selects it), else the `Error:` line with the failure's whole context
/// chain on stderr. The process exit code is the failure's own
/// ([`exit_code_for`]: `2` for a usage failure, `1` otherwise).
///
/// [`exit_code_for`]: crate::public_command::exit_code_for
pub(crate) fn report_failure(error: &anyhow::Error, json: bool) -> i32 {
    if json {
        let message = error.to_string();
        print_json_error("error", json_error_reason(error, &message), &message);
    } else {
        eprintln!("Error: {error:#}");
    }
    crate::public_command::exit_code_for(error)
}

#[cfg(test)]
mod tests {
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
        let timed_out = anyhow::anyhow!(
            "Timed out after 30s waiting for the Eukhe daemon response to \"list\"."
        );
        assert_eq!(
            json_error_reason(&timed_out, &timed_out.to_string()),
            "timeout"
        );
        let connect = anyhow::anyhow!(
            "Failed to connect to the Eukhe daemon: connect ENOENT /s. Socket: /s."
        );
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
        // A plain failure is never `unknown_command` or `invalid_arguments`:
        // the UsageError carrier decides the argument classes, so even an
        // "Unknown ..." message from a non-UsageError stays `api_error`.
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
}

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

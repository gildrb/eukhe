use std::io::IsTerminal as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
  Text,
  Json,
}

impl Format {
  pub(crate) fn of(json: bool) -> Self {
    if json {
      Self::Json
    } else {
      Self::Text
    }
  }
}

pub(crate) fn json_document<T: serde::Serialize>(value: &T) -> anyhow::Result<String> {
  if std::io::stdout().is_terminal() {
    serde_json::to_string_pretty(value).map_err(anyhow::Error::msg)
  } else {
    json_line(value)
  }
}

/// # Errors
pub(crate) fn print_json_document<T: serde::Serialize>(value: &T) -> anyhow::Result<()> {
  println!("{}", json_document(value)?);
  Ok(())
}

pub(crate) fn print_result<T: serde::Serialize>(value: &T) -> i32 {
  crate::public_command::finish(print_json_document(value))
}

/// # Errors
pub(crate) fn print_json_line<T: serde::Serialize>(value: &T) -> anyhow::Result<()> {
  println!("{}", json_line(value)?);
  Ok(())
}

/// # Errors
pub(crate) fn json_line<T: serde::Serialize>(value: &T) -> anyhow::Result<String> {
  serde_json::to_string(value).map_err(anyhow::Error::msg)
}

pub(crate) fn json_error_line(status: &str, reason: &str, message: &str) -> String {
  serde_json::json!({
      "status": status,
      "reason": reason,
      "message": message,
  })
  .to_string()
}

pub(crate) fn print_json_error(status: &str, reason: &str, message: &str) {
  eprintln!("{}", json_error_line(status, reason, message));
}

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

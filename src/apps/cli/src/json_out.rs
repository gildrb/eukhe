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

pub(crate) fn json_error_reason(error: &anyhow::Error) -> &'static str {
  use crate::public_command::UsageError;
  use eukhe_client::daemon_client::{is_connect_failure, is_daemon_timeout, is_daemon_unreachable};

  if let Some(usage) = error.downcast_ref::<UsageError>() {
    return match usage {
      UsageError::UnknownCommand { .. } => "unknown_command",
      UsageError::InvalidArguments(_) => "invalid_arguments",
    };
  }
  if is_daemon_timeout(error) {
    "timeout"
  } else if error.is::<crate::daemon_command::DaemonClosed>()
    || is_connect_failure(error)
    || is_daemon_unreachable(error)
  {
    "network_error"
  } else {
    "api_error"
  }
}

pub(crate) fn report_failure(error: &anyhow::Error, json: bool) -> i32 {
  if json {
    let message = error.to_string();
    print_json_error("error", json_error_reason(error), &message);
  } else {
    eprintln!("Error: {error:#}");
  }
  crate::public_command::exit_code_for(error)
}

#[cfg(test)]
#[path = "json_out_tests.rs"]
mod tests;

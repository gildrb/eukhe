use anyhow::Result;
use eukhe_types::daemon::{DaemonErrorInfo, DaemonResponse, KERNEL_NOT_RUNNING_MESSAGE};
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub struct RequestRejected {
  pub command: String,
  pub message: String,
  pub error_info: Option<DaemonErrorInfo>,
}

impl std::fmt::Display for RequestRejected {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      f,
      "the daemon rejected the {} request: {}",
      self.command, self.message
    )
  }
}

impl std::error::Error for RequestRejected {}

#[must_use]
pub fn is_daemon_rejection(error: &anyhow::Error) -> bool {
  error
    .chain()
    .any(|cause| cause.downcast_ref::<RequestRejected>().is_some())
}

#[derive(Debug, thiserror::Error)]
pub enum CommandFailed {
  #[error("{}", message.as_deref().unwrap_or("the command failed"))]
  Refused { message: Option<String> },
  #[error("{0:#}")]
  Request(#[source] anyhow::Error),
}

impl CommandFailed {
  /// # Errors
  pub fn check(settled: Result<DaemonResponse>) -> Result<DaemonResponse, Self> {
    settled.map_or_else(
      |error| Err(Self::Request(error)),
      |response| {
        if response.success {
          Ok(response)
        } else {
          Err(Self::Refused {
            message: response.error,
          })
        }
      },
    )
  }
}

#[derive(Debug, PartialEq)]
pub struct ForeignDaemon {
  pub socket_path: std::path::PathBuf,
  pub greeting: ForeignGreeting,
}

#[derive(Debug, PartialEq)]
pub enum ForeignGreeting {
  Protocol(String),
  Unparseable(String),
}

impl std::fmt::Display for ForeignDaemon {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let socket = self.socket_path.display();
    match &self.greeting {
      ForeignGreeting::Protocol(name) => {
        write!(
          f,
          "the daemon on {socket} speaks an unknown protocol \"{name}\""
        )
      }
      ForeignGreeting::Unparseable(line) => {
        write!(
          f,
          "the daemon on {socket} sent an unparseable handshake: {line}"
        )
      }
    }
  }
}

impl std::error::Error for ForeignDaemon {}

#[must_use]
pub fn is_foreign_daemon(error: &anyhow::Error) -> bool {
  error
    .chain()
    .any(|cause| cause.downcast_ref::<ForeignDaemon>().is_some())
}

#[derive(Debug, thiserror::Error)]
pub(super) enum DaemonConnectFailed {
  #[error(
        "Timed out after {timeout_ms}ms connecting to the Eukhe daemon. Socket: {}.",
        socket_path.display()
    )]
  TimedOut {
    timeout_ms: u64,
    socket_path: std::path::PathBuf,
  },
  #[error("Failed to connect to the Eukhe daemon. Socket: {}.", socket_path.display())]
  Refused { socket_path: std::path::PathBuf },
}

#[must_use]
pub fn is_connect_failure(error: &anyhow::Error) -> bool {
  error.downcast_ref::<DaemonConnectFailed>().is_some()
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct DaemonTimeout(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Peer {
  Daemon,
  Session,
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub(super) struct ConnectionClosed {
  pub(super) peer: Peer,
  pub(super) message: std::borrow::Cow<'static, str>,
}

#[must_use]
pub fn is_session_connection_closed(error: &anyhow::Error) -> bool {
  error.chain().any(|cause| {
    cause
      .downcast_ref::<ConnectionClosed>()
      .is_some_and(|closed| closed.peer == Peer::Session)
  })
}

#[must_use]
pub fn is_daemon_timeout(error: &anyhow::Error) -> bool {
  error.chain().any(|cause| {
    cause.is::<DaemonTimeout>()
      || matches!(
        cause.downcast_ref::<DaemonConnectFailed>(),
        Some(DaemonConnectFailed::TimedOut { .. })
      )
  })
}

#[must_use]
pub fn is_daemon_unreachable(error: &anyhow::Error) -> bool {
  is_daemon_timeout(error)
    || error
      .chain()
      .any(<dyn std::error::Error>::is::<ConnectionClosed>)
}

#[must_use]
pub fn is_kernel_not_running(error: &anyhow::Error) -> bool {
  error.chain().any(|cause| {
    cause
      .downcast_ref::<RequestRejected>()
      .is_some_and(|rejected| rejected.message == KERNEL_NOT_RUNNING_MESSAGE)
  })
}

pub(super) fn response_data_or_error(name: &str, response: DaemonResponse) -> Result<Value> {
  if !response.success {
    let message = response
      .error
      .unwrap_or_else(|| "unknown error".to_string());
    return Err(anyhow::Error::new(RequestRejected {
      command: name.to_string(),
      message,
      error_info: response.error_info,
    }));
  }
  Ok(response.data.unwrap_or(Value::Null))
}

#[must_use]
pub fn rejected_provider_unauthenticated(error: &anyhow::Error) -> Option<String> {
  error
    .chain()
    .filter_map(|cause| cause.downcast_ref::<RequestRejected>())
    .find_map(|rejected| {
      if let Some(DaemonErrorInfo::ModelProviderUnauthenticated { provider }) = &rejected.error_info
      {
        Some(provider.clone())
      } else {
        None
      }
    })
}

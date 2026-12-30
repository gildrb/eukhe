use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub(crate) enum DaemonLinkError {
  #[error("timed out connecting to the daemon socket")]
  ConnectTimeout,
  #[error(transparent)]
  Connect(anyhow::Error),
  #[error("the daemon did not send its handshake")]
  HandshakeTimeout,
  #[error("the daemon connection closed before the handshake")]
  HandshakeClosed,
  #[error(transparent)]
  Encode(serde_json::Error),
  #[error("the daemon connection is closed")]
  Closed,
  #[error("timed out waiting for the daemon response")]
  ResponseTimeout,
  #[error("the daemon connection closed mid-request")]
  ClosedMidRequest,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DaemonCommandError {
  #[error(transparent)]
  Link(#[from] DaemonLinkError),
  #[error("{}", message.as_deref().unwrap_or("unknown error"))]
  Refused { message: Option<String> },
  #[error(transparent)]
  Encode(serde_json::Error),
  #[error(transparent)]
  Decode(serde_json::Error),
  #[error("the daemon returned no session input pause id")]
  NoPauseId,
  #[error("get_rlm_children answered no children array")]
  NoChildrenArray,
  #[error("the daemon's answer lacks {0}")]
  MissingField(&'static str),
  #[error("Unknown ACP session: {session_id}")]
  UnknownSession { session_id: String },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum AcpRefusal {
  #[error("Unknown ACP session: {session_id}")]
  UnknownSession { session_id: String },
  #[error("ACP session is closing: {session_id}")]
  Closing { session_id: String },
  #[error("ACP session is already closing: {session_id}")]
  AlreadyClosing { session_id: String },
  #[error("ACP session is cancelling: {session_id}")]
  Cancelling { session_id: String },
  #[error("ACP session stop failed: {source}")]
  StopFailed {
    #[source]
    source: Arc<DaemonCommandError>,
  },
  #[error("A prompt turn is already running for this ACP session")]
  TurnRunning,
}

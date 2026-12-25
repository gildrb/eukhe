pub use eukhe_types::daemon::{
  DaemonClosingReason, DaemonCommand, DaemonCommandEnvelope as WireCommandEnvelope,
  DaemonCommandFrameType, DaemonErrorInfo, DaemonEventCursor, DaemonEventId, DaemonEventMeta,
  DaemonEventSequence, DaemonOutbound, DaemonProtocolInfo, DaemonReplayInfo, DaemonReplayStatus,
  DaemonResponse, DaemonResumeCursor, DaemonRuntimeIdentity, DaemonSavedSessionInfo,
  DaemonServerCapability, DaemonSessionClosedReason, DaemonSessionSnapshot, DaemonWorkerDescriptor,
  DaemonWorkerLifecycle, DurableDaemonCreateCommand, DAEMON_PROTOCOL_NAME, DAEMON_PROTOCOL_VERSION,
  DAEMON_SCHEMA_ID, DAEMON_SCHEMA_REVISION,
};
use serde_json::Value;

/// Minimum protocol version accepted in command envelopes (TS parity).
pub const DAEMON_COMMAND_ENVELOPE_MIN_PROTOCOL_VERSION: u64 = DAEMON_PROTOCOL_VERSION;
/// App version reported in `daemon_hello` for stale-daemon detection.
/// The product version the daemon reports in every `daemon_hello`
/// (`appVersion`): the TS daemon reports its own `VERSION` constant, and the
/// CLI's `doctor`/`status` "current" classification compares against the same
/// value, so this must stay the bare product version (the build identity
/// marker lives in `runtime.buildId`).
pub const DAEMON_APP_VERSION: &str = eukhe_build_info::VERSION;

/// Command types the daemon recognizes (TS `DAEMON_COMMAND_TYPES`, the 106
/// client command types in TS declared order, followed by the Rust-native
/// supervisor/worker frames the Rust daemon additionally accepts).
pub const KNOWN_COMMAND_TYPES: &[&str] = &[
  "ack_result",
  "list",
  "list_agent_peers",
  "get_direct_worker_transport",
  "roster_subscribe",
  "roster_unsubscribe",
  "list_saved_sessions",
  "create",
  "attach",
  "reattach",
  "detach",
  "complete_owned_session",
  "promote_owned_session",
  "kill",
  "rename",
  "prompt",
  "cancel_prompt_admission",
  "prompt_and_wait",
  "steer",
  "follow_up",
  "restore_next_turn",
  "restore_actions",
  "append_custom_message",
  "resume_queue",
  "send_message",
  "agent_messages_status",
  "agent_messages_pause",
  "agent_messages_resume",
  "agent_messages_clear",
  "abort",
  "abort_and_send_queued",
  "start_side_question",
  "abort_side_question",
  "execute_bash",
  "execute_bash_and_wait",
  "abort_bash",
  "cancel_rlm_child",
  "delete_rlm_subagent",
  "wait_for_idle",
  "wait_for_headless_completion",
  "get_session_header",
  "get_state",
  "get_connection_state",
  "get_messages",
  "get_rlm_children",
  "get_session_stats",
  "get_context_tree",
  "get_commands",
  "get_resource_snapshot",
  "replace_acp_mcp_servers",
  "get_model_catalog",
  "get_available_models",
  "get_queue",
  "mutate_queued_message",
  "clear_queue",
  "abort_and_clear_queue",
  "acquire_session_input_pause",
  "release_session_input_pause",
  "cron_list",
  "heartbeats_list",
  "heartbeat_manage",
  "cron_add",
  "cron_cancel",
  "heartbeat_get",
  "heartbeat_set",
  "heartbeat_update",
  "set_model",
  "cycle_model",
  "set_scoped_models",
  "set_thinking_level",
  "cycle_thinking_level",
  "set_service_tier",
  "set_transport",
  "set_steering_mode",
  "set_follow_up_mode",
  "set_auto_compaction",
  "set_auto_retry",
  "compact",
  "refine",
  "abort_compaction",
  "abort_branch_summary",
  "abort_retry",
  "reload",
  "new_session",
  "switch_session",
  "fork",
  "navigate_tree",
  "import_jsonl",
  "export_html",
  "export_jsonl",
  "set_session_name",
  "get_rlm_max_depth_status",
  "set_rlm_max_depth",
  "rename_saved_session",
  "delete_saved_session",
  "get_session_context",
  "get_session_tree",
  "get_user_messages_for_forking",
  "get_last_assistant_text",
  "get_system_prompt",
  "get_tool_definition",
  "set_session_entry_label",
  "retry_worker",
  "restart",
  "shutdown",
  "list_kernel_bash",
  "tail_kernel_bash",
  "kill_kernel_bash",
  "answer_editor_permission",
  "relay_editor_permission",
  "relay_ran_effect",
  "worker_register",
  "worker_roster_delta",
  "provider_admission_acquire",
  "get_worker_peer_transport",
  "get_mcp_connections",
  "set_mcp_static_token",
  "remove_mcp_connection",
  "mark_anthropic_warning_shown",
  "get_chat_view",
  "get_memory",
  "get_memory_tree",
  "get_state_tree",
  "subscribe_state_tree",
  "unsubscribe_state_tree",
  "get_state_rewind_plan",
  "agent_reply",
  "get_run_outcome",
  "get_worker_liveness",
  "cvar",
  "cvar_save",
  "register_headless_parent",
  "headless_parent_receipt",
  "get_unknown_effects",
  "get_ran_effects",
  "resolve_unknown_effect",
  "get_budget",
  "set_budget",
  "set_budget_limits",
  "add_budget",
  "audit_budget",
  "undo_turn",
  "get_turn_diff",
  "set_acceptance",
  "get_acceptance",
  "refresh_models",
];

/// Parsed client command envelope.
#[derive(Debug, Clone)]
pub struct DaemonCommandEnvelope {
  pub id: String,
  pub protocol: DaemonProtocolInfo,
  pub client_id: Option<String>,
  pub command: DaemonCommand,
}

/// Envelope parse failure with TS-parity error strings.
#[derive(Debug, Clone, thiserror::Error)]
pub enum EnvelopeParseError {
  #[error("Daemon commands require protocol {0} or newer")]
  ProtocolTooOld(u64),
  /// The client speaks a newer protocol than this daemon: the client
  /// is newer than the daemon, not older.
  #[error("Daemon command protocol {client} is newer than this daemon's protocol {daemon}: the client is newer than the daemon")]
  ProtocolTooNew { client: u64, daemon: u64 },
  #[error("Unknown daemon command: {0}")]
  UnknownCommand(String),
  #[error("Invalid daemon command: {0}")]
  Invalid(String),
}

impl EnvelopeParseError {
  #[must_use]
  pub fn is_unknown_command(&self) -> bool {
    matches!(self, EnvelopeParseError::UnknownCommand(_))
  }
}

/// Current protocol identity for this build.
#[must_use]
pub fn current_protocol_info() -> DaemonProtocolInfo {
  DaemonProtocolInfo {
    name: DAEMON_PROTOCOL_NAME.to_string(),
    version: DAEMON_PROTOCOL_VERSION,
  }
}

/// TS `normalizeClientCapabilities`: filter against the supported set.
#[must_use]
pub fn normalize_client_capabilities(capabilities: &[String]) -> Vec<String> {
  capabilities
    .iter()
    .filter(|cap| supported_client_capabilities().contains(&DaemonServerCapability::parse(cap)))
    .cloned()
    .collect()
}

#[must_use]
pub fn default_client_capabilities() -> Vec<String> {
  vec!["attach_snapshot".to_string(), "event_sequence".to_string()]
}

#[must_use]
pub fn supported_client_capabilities() -> &'static [DaemonServerCapability] {
  &[
    DaemonServerCapability::AttachSnapshot,
    DaemonServerCapability::EventSequence,
    DaemonServerCapability::SlimAttach,
    DaemonServerCapability::ChunkedSnapshot,
    DaemonServerCapability::ClientOwnedSessions,
    DaemonServerCapability::ElideSnapshotImages,
    // An editor attached through ACP: asked before each irreversible
    // effect (`editor_permission` frames).
    DaemonServerCapability::EditorPermission,
  ]
}

#[must_use]
pub fn default_server_capabilities() -> Vec<DaemonServerCapability> {
  supported_client_capabilities()
    .to_vec()
    .into_iter()
    .chain([
      DaemonServerCapability::DeleteRlmSubagent,
      DaemonServerCapability::HeartbeatCatalog,
      DaemonServerCapability::HeartbeatManagement,
      DaemonServerCapability::ModelCatalog,
      DaemonServerCapability::SideQuestionTranscript,
      DaemonServerCapability::TransientBash,
      DaemonServerCapability::KernelBashActivity,
      DaemonServerCapability::FactoryActivity,
      DaemonServerCapability::WorkflowActivity,
      DaemonServerCapability::SessionInputAdmission,
      DaemonServerCapability::PromptAdmissionCancellation,
      DaemonServerCapability::OwnedPromptCancellation,
      DaemonServerCapability::QueueMessageMutation,
      DaemonServerCapability::AuthoritativeChildRoster,
      DaemonServerCapability::OwnedSessionRecoveryContext,
      DaemonServerCapability::RlmQuiescenceBarrier,
      DaemonServerCapability::SessionInputPause,
      DaemonServerCapability::AcpMcpServers,
      DaemonServerCapability::AbortAndSendQueued,
      DaemonServerCapability::AgentRoster,
      DaemonServerCapability::DirectPeerTransport,
      DaemonServerCapability::parse(eukhe_types::daemon::CHAT_VIEW_CAPABILITY),
      DaemonServerCapability::parse(eukhe_types::daemon::MEMORY_CAPABILITY),
      DaemonServerCapability::parse(eukhe_types::daemon::MEMORY_TREE_CAPABILITY),
      DaemonServerCapability::parse(eukhe_types::daemon::STATE_TREE_CAPABILITY),
      DaemonServerCapability::parse(eukhe_types::daemon::IDLE_SHUTDOWN_CAPABILITY),
    ])
    .collect()
}

/// Parse a client command line the way the TS supervisor does: only
/// `type: "command"` envelopes are accepted; bare commands fail with the
/// protocol error, because the supervisor has no pre-envelope clients.
/// Unknown command types are preserved as an error so callers can reply
/// with the exact TS wire error.
///
/// # Errors
///
/// Returns an error when the line is not valid JSON, is not a
/// `type: "command"` envelope (bare commands fail as protocol-too-old),
/// the envelope is malformed (missing id, a non-string clientId, a bad
/// command payload), the protocol is too old or newer than this daemon's,
/// or the command type is unknown (`EnvelopeParseError`).
pub fn parse_supervisor_command_line(
  line: &str,
) -> Result<DaemonCommandEnvelope, EnvelopeParseError> {
  let mut value: Value = serde_json::from_str(line)
    .map_err(|e| EnvelopeParseError::Invalid(format!("invalid JSON: {e}")))?;
  if value.get("type").and_then(Value::as_str) != Some("command") {
    return Err(EnvelopeParseError::ProtocolTooOld(
      DAEMON_COMMAND_ENVELOPE_MIN_PROTOCOL_VERSION,
    ));
  }
  let Some(obj) = value.as_object_mut() else {
    return Err(::core::convert::Into::into(EnvelopeParseError::Invalid(
      "command line is not an object".into(),
    )));
  };
  let envelope_id = obj
    .get("id")
    .and_then(Value::as_str)
    .ok_or_else(|| EnvelopeParseError::Invalid("command envelope is missing id".into()))?
    .to_string();
  let Some(protocol) = obj.get("protocol") else {
    return Err(::core::convert::Into::into(
      EnvelopeParseError::ProtocolTooOld(DAEMON_COMMAND_ENVELOPE_MIN_PROTOCOL_VERSION),
    ));
  };
  let name = protocol.get("name").and_then(Value::as_str).unwrap_or("");
  let version = protocol.get("version").and_then(Value::as_u64).unwrap_or(0);
  if name != DAEMON_PROTOCOL_NAME || version < DAEMON_COMMAND_ENVELOPE_MIN_PROTOCOL_VERSION {
    return Err(EnvelopeParseError::ProtocolTooOld(
      DAEMON_COMMAND_ENVELOPE_MIN_PROTOCOL_VERSION,
    ));
  }
  if version > DAEMON_PROTOCOL_VERSION {
    return Err(EnvelopeParseError::ProtocolTooNew {
      client: version,
      daemon: DAEMON_PROTOCOL_VERSION,
    });
  }
  let protocol = DaemonProtocolInfo {
    name: name.to_string(),
    version,
  };
  let client_id = match obj.get("clientId") {
    None | Some(Value::Null) => None,
    Some(Value::String(s)) => Some(s.clone()),
    Some(_) => {
      return Err(EnvelopeParseError::Invalid(
        "clientId must be a string".into(),
      ))
    }
  };
  let Some(command_value) = obj.remove("command") else {
    return Err(::core::convert::Into::into(EnvelopeParseError::Invalid(
      "command envelope is missing command".into(),
    )));
  };
  // Keep the tag for the error after deserialization consumes the command value.
  let type_name = command_value
    .get("type")
    .and_then(Value::as_str)
    .unwrap_or("unknown")
    .to_string();
  let Ok(command) = serde_json::from_value::<DaemonCommand>(command_value) else {
    if !KNOWN_COMMAND_TYPES.contains(&type_name.as_str()) {
      return Err(EnvelopeParseError::UnknownCommand(type_name));
    }
    return Err(EnvelopeParseError::Invalid(format!(
      "malformed {type_name} command"
    )));
  };
  Ok(DaemonCommandEnvelope {
    id: envelope_id,
    protocol,
    client_id,
    command,
  })
}

/// `proc:<start_time>` identity of a process (shared platform contract).
/// `None` when the platform has no procfs identity.
#[must_use]
pub fn process_start_id(pid: u32) -> Option<String> {
  eukhe_types::platform::process::process_start_id(pid)
}

/// Port of `createDaemonEventMeta`.
pub fn create_daemon_event_meta(
  active_session_id: &str,
  sequence: DaemonEventSequence,
  emitted_at: Option<String>,
  generation: Option<&str>,
) -> DaemonEventMeta {
  DaemonEventMeta {
    id: format!("{active_session_id}:{sequence}"),
    protocol: current_protocol_info(),
    active_session_id: Some(active_session_id.to_string()),
    sequence: Some(sequence),
    cursor: Some(DaemonEventCursor {
      generation: generation.unwrap_or(active_session_id).to_string(),
      sequence,
    }),
    emitted_at: emitted_at.unwrap_or_else(crate::util::now_iso),
    replayed: None,
  }
}

/// Port of `createDaemonReplayInfo`.
#[must_use]
pub fn create_daemon_replay_info(
  resume_cursor: Option<&DaemonResumeCursor>,
  last_event_sequence: DaemonEventSequence,
  generation: &str,
) -> DaemonReplayInfo {
  let to_cursor = DaemonEventCursor {
    generation: generation.to_string(),
    sequence: last_event_sequence,
  };
  let Some(resume) = resume_cursor else {
    return DaemonReplayInfo {
      status: DaemonReplayStatus::Complete,
      from_sequence: None,
      to_sequence: last_event_sequence,
      from_cursor: None,
      to_cursor: Some(to_cursor),
      reason: None,
    };
  };
  let resume_sequence = resume
    .sequence
    .or(resume.event_sequence)
    .unwrap_or_default();
  let from_cursor = resume
    .generation
    .as_deref()
    .map(|generation| DaemonEventCursor {
      generation: generation.to_string(),
      sequence: resume_sequence,
    });
  let unavailable = |reason: &str| DaemonReplayInfo {
    status: DaemonReplayStatus::Unavailable,
    from_sequence: Some(resume_sequence),
    to_sequence: last_event_sequence,
    from_cursor: from_cursor.clone(),
    to_cursor: Some(to_cursor.clone()),
    reason: Some(reason.to_string()),
  };
  if let Some(from) = &from_cursor {
    if from.generation != generation {
      return unavailable("event_generation_changed");
    }
  }
  if resume_sequence > last_event_sequence {
    return unavailable("resume_cursor_ahead_of_session");
  }
  if resume_sequence == last_event_sequence {
    return DaemonReplayInfo {
      status: DaemonReplayStatus::Complete,
      from_sequence: Some(resume_sequence),
      to_sequence: last_event_sequence,
      from_cursor,
      to_cursor: Some(to_cursor),
      reason: None,
    };
  }
  unavailable("event_replay_not_available")
}

/// Response constructors with the TS shape (`type: "response"` included on
/// serialize by the `DaemonOutbound::Response` variant; standalone responses
/// add the tag here).
pub fn response_success(id: Option<&str>, command: &str, data: Option<Value>) -> DaemonResponse {
  DaemonResponse {
    id: id.map(str::to_string),
    command: command.to_string(),
    success: true,
    data,
    error: None,
    error_info: None,
  }
}

/// A create rejection the worker typed on the wire (`errorInfo`): the
/// create relay answers the worker's message verbatim, never under the
/// untyped `session worker create failed:` wrap - the typed text is the
/// user-facing refusal (the session-hold rejection), and the client
/// renders or acts on the wire info itself.
#[derive(Debug)]
pub(crate) struct TypedCreateRejection {
  pub message: String,
  pub error_info: DaemonErrorInfo,
}

impl std::fmt::Display for TypedCreateRejection {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for TypedCreateRejection {}

/// Refusals travel with their wire metadata. Dispatch supplies the
/// command and request id.
#[derive(Debug)]
pub(crate) struct CommandFailure {
  pub message: String,
  pub error_info: Option<DaemonErrorInfo>,
}

impl CommandFailure {
  pub(crate) fn plain(message: impl Into<String>) -> Self {
    Self {
      message: message.into(),
      error_info: None,
    }
  }

  fn response(self, id: Option<&str>, command: &str) -> DaemonResponse {
    DaemonResponse {
      id: id.map(str::to_owned),
      command: command.to_owned(),
      success: false,
      data: None,
      error: Some(self.message),
      error_info: self.error_info,
    }
  }
}

impl From<anyhow::Error> for CommandFailure {
  fn from(error: anyhow::Error) -> Self {
    Self::plain(error.to_string())
  }
}

impl From<eukhe_durable::session::SessionError> for CommandFailure {
  fn from(error: eukhe_durable::session::SessionError) -> Self {
    Self::plain(error.to_string())
  }
}

#[must_use]
pub fn response_failure(
  id: Option<&str>,
  command: &str,
  error: &str,
  error_info: Option<DaemonErrorInfo>,
) -> DaemonResponse {
  CommandFailure {
    message: error.to_owned(),
    error_info,
  }
  .response(id, command)
}

/// Render a command result once, preserving any structured refusal.
pub(crate) fn result_response(
  id: Option<&str>,
  command: &str,
  result: Result<Option<Value>, impl Into<CommandFailure>>,
) -> DaemonResponse {
  (result).map_or_else(
    |error| error.into().response(id, command),
    |data| response_success(id, command, data),
  )
}

/// A supervisor arm's local answer: one response line, and the client
/// connection stays open (the dispatch tuple's `false`).
#[must_use]
pub(crate) fn local_reply(response: &DaemonResponse) -> (Vec<Value>, bool) {
  (vec![response_line(response)], false)
}

/// Serialize a standalone response line (`type: "response"`).
///
/// The key order matches the TS wire bytes (`daemon-protocol.ts` `success`/
/// `failure`): `id`, `type`, `command`, `success`, then `data` or
/// `error`/`errorInfo`. `type` is inserted at its TS position, not appended:
/// the JSON map preserves insertion order (the workspace's `serde_json`
/// runs with `preserve_order`), so a trailing insert would emit the tag last.
#[must_use]
pub fn response_line(response: &DaemonResponse) -> Value {
  let mut obj = serde_json::Map::new();
  if let Some(id) = &response.id {
    obj.insert("id".to_string(), Value::String(id.clone()));
  }
  obj.insert("type".to_string(), Value::String("response".to_string()));
  obj.insert(
    "command".to_string(),
    Value::String(response.command.clone()),
  );
  obj.insert("success".to_string(), Value::Bool(response.success));
  match (&response.data, &response.error) {
    (Some(data), _) => {
      obj.insert("data".to_string(), data.clone());
    }
    (None, Some(error)) => {
      obj.insert("error".to_string(), Value::String(error.clone()));
    }
    (None, None) => {}
  }
  if let Some(error_info) = &response.error_info {
    obj.insert(
      "errorInfo".to_string(),
      serde_json::to_value(error_info).unwrap_or(Value::Null),
    );
  }
  Value::Object(obj)
}

/// Serialize a standalone response line (`type: "response"`) straight to
/// bytes.
///
/// Byte-identical to `serde_json::to_vec(&response_line(response))` — the
/// same keys in the same TS wire order — but the data tree is borrowed, not
/// cloned: [`response_line`] inserts `data.clone()` into a fresh map, which
/// the caller immediately serializes, so every response line paid a
/// full-payload deep clone on the way to the wire. The worker writes one
/// response line per command; at MB-class payloads (attach snapshots,
/// `get_messages` histories) the clone dominated the response path's
/// transient allocations.
#[must_use]
pub fn response_line_bytes(response: &DaemonResponse) -> Vec<u8> {
  let mut buf = Vec::with_capacity(256);
  if write_response_line(&mut buf, response).is_err() {
    return Vec::new();
  }
  buf
}

/// The line of a successful answer whose `data` serializes as it is
/// written: the bytes [`response_line_bytes`] writes for the response
/// holding `data` as a tree, without building that tree.
pub(crate) fn success_line_bytes(
  command: &str,
  data: &impl serde::Serialize,
) -> serde_json::Result<Vec<u8>> {
  let mut buf = Vec::new();
  write_response_head(&mut buf, /*id*/ None, command, /*success*/ true)?;
  buf.extend_from_slice(b",\"data\":");
  serde_json::to_writer(&mut buf, data)?;
  buf.push(b'}');
  Ok(buf)
}

/// Write the response line's wire bytes into `buf`: the TS key order from
/// [`response_line`], each value serialized in place instead of being
/// cloned into an intermediate tree first.
fn write_response_line(buf: &mut Vec<u8>, response: &DaemonResponse) -> serde_json::Result<()> {
  write_response_head(
    buf,
    response.id.as_deref(),
    &response.command,
    response.success,
  )?;
  match (&response.data, &response.error) {
    (Some(data), _) => {
      buf.extend_from_slice(b",\"data\":");
      serde_json::to_writer(&mut *buf, data)?;
    }
    (None, Some(error)) => {
      buf.extend_from_slice(b",\"error\":");
      serde_json::to_writer(&mut *buf, error)?;
    }
    (None, None) => {}
  }
  if let Some(error_info) = &response.error_info {
    buf.extend_from_slice(b",\"errorInfo\":");
    let error_info = serde_json::to_value(error_info).unwrap_or(Value::Null);
    serde_json::to_writer(&mut *buf, &error_info)?;
  }
  buf.push(b'}');
  Ok(())
}

/// The opening of a response line, through its `success`.
fn write_response_head(
  buf: &mut Vec<u8>,
  id: Option<&str>,
  command: &str,
  success: bool,
) -> serde_json::Result<()> {
  buf.push(b'{');
  if let Some(id) = id {
    buf.extend_from_slice(b"\"id\":");
    serde_json::to_writer(&mut *buf, id)?;
    buf.push(b',');
  }
  buf.extend_from_slice(b"\"type\":\"response\",\"command\":");
  serde_json::to_writer(&mut *buf, command)?;
  buf.extend_from_slice(b",\"success\":");
  serde_json::to_writer(&mut *buf, &success)?;
  Ok(())
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;

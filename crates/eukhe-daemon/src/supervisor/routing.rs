use super::{
  anyhow, attach_client_capabilities, bail, client_command_payload, json, local_reply, mpsc,
  oneshot, response_failure, response_line, response_success, stream_attach, wants_chunked, Arc,
  DaemonCommand, DaemonResponse, Duration, Outbound, ResidentWorker, Result, RouteAdmission,
  SnapshotPurpose, Supervisor, Value, WorkerReply, WorkerRequest,
};
use anyhow::Context as _;
use eukhe_types::daemon::DaemonWorkerCommand;
use eukhe_types::daemon::StopOutcome;

pub(super) enum WakeRoute {
  Woken(Arc<ResidentWorker>),
  Fallthrough(String),
}

pub(crate) const ROUTE_TIMEOUT_MS: u64 = 30_000;
pub(crate) const SUMMARY_TIMEOUT_MS: u64 = 5_000;
pub(crate) const WORKER_NOT_CONNECTED: &str = "Session worker is not connected";
pub(crate) const WORKER_SOCKET_CLOSED: &str = "Daemon worker socket closed";

pub(super) async fn fail_unsent_request(resident: &Arc<ResidentWorker>, request_id: &str) {
  if let Some(reply) = resident.pending.lock().await.remove(request_id) {
    let _ = reply.send(WorkerReply::Typed(response_failure(
      Some(request_id),
      "route",
      WORKER_NOT_CONNECTED,
      None,
    )));
  }
}

struct ReplySlot<'a> {
  resident: &'a Arc<ResidentWorker>,
  cmd_tx: &'a mpsc::Sender<WorkerRequest>,
  request_id: String,
  parked: bool,
  watch: bool,
}

impl Drop for ReplySlot<'_> {
  fn drop(&mut self) {
    let request_id = std::mem::take(&mut self.request_id);
    if self.parked && self.watch {
      let cancel = DaemonWorkerCommand::CancelRequest {
        id: None,
        request_id: request_id.clone(),
        rest: serde_json::Map::default(),
      };
      if let Ok(payload) = serde_json::to_value(&cancel) {
        let _ = self.cmd_tx.try_send(WorkerRequest {
          request_id: uuid::Uuid::new_v4().to_string(),
          command_type: "cancel_request".to_string(),
          payload,
        });
      }
    }
    if let Ok(mut pending) = self.resident.pending.try_lock() {
      pending.remove(&request_id);
    } else {
      let resident = Arc::clone(self.resident);
      tokio::spawn(async move {
        resident.pending.lock().await.remove(&request_id);
      });
    }
  }
}

pub(crate) const WORKER_REQUEST_TIMEOUT_MS: u64 = 24 * 60 * 60 * 1000;

fn prompt_runs_session_command(command: &DaemonCommand) -> bool {
  let DaemonCommand::Prompt { message, input, .. } = command else {
    return false;
  };
  input.custom_message.is_none()
    && input
      .images
      .as_ref()
      .and_then(Value::as_array)
      .is_none_or(Vec::is_empty)
    && eukhe_core::durable::classify_session_command(message).is_some()
}

pub(crate) fn client_route(command: &DaemonCommand) -> (u64, RouteAdmission) {
  if matches!(
    command,
    DaemonCommand::PromptAndWait { .. }
      | DaemonCommand::WaitForIdle { .. }
      | DaemonCommand::WaitForHeadlessCompletion { .. }
      | DaemonCommand::Compact { .. }
      | DaemonCommand::NavigateTree { .. }
      | DaemonCommand::RelayEditorPermission { .. }
  ) || prompt_runs_session_command(command)
  {
    (WORKER_REQUEST_TIMEOUT_MS, RouteAdmission::Watch)
  } else if matches!(command, DaemonCommand::Kill { .. }) {
    (
      crate::timeouts::derived().stop_grace_ms,
      RouteAdmission::Control,
    )
  } else if matches!(
    command,
    DaemonCommand::Abort { .. } | DaemonCommand::GetState { .. }
  ) {
    (ROUTE_TIMEOUT_MS, RouteAdmission::Control)
  } else {
    (ROUTE_TIMEOUT_MS, RouteAdmission::ClientRequest)
  }
}

struct AttachTarget<'a> {
  recovery_config: Option<&'a Value>,
  purpose: SnapshotPurpose,
  client_capabilities: Vec<String>,
  editor: bool,
}

fn attach_target(command: &DaemonCommand) -> Option<AttachTarget<'_>> {
  let (capabilities, recovery_config, purpose) = match command {
    DaemonCommand::Attach {
      capabilities,
      recovery_config,
      ..
    } => (capabilities, recovery_config, SnapshotPurpose::Attach),
    DaemonCommand::Reattach {
      capabilities,
      recovery_config,
      ..
    } => (capabilities, recovery_config, SnapshotPurpose::Replacement),
    _ => return None,
  };
  let client_capabilities = attach_client_capabilities(capabilities.as_deref());
  let editor = client_capabilities
    .iter()
    .any(|cap| cap == crate::editor_permission::EDITOR_PERMISSION_CAPABILITY);
  Some(AttachTarget {
    recovery_config: recovery_config.as_ref(),
    purpose,
    client_capabilities,
    editor,
  })
}

fn is_rlm_child(descriptor: &eukhe_types::daemon::DaemonWorkerDescriptor) -> bool {
  descriptor
    .create_command
    .rest
    .get("rlmDepth")
    .and_then(Value::as_u64)
    .unwrap_or(0)
    >= 1
}

fn streamed_attach_lines(
  mut response: DaemonResponse,
  data: Value,
  active_session_id: &str,
  purpose: SnapshotPurpose,
) -> Vec<Value> {
  match stream_attach(data, active_session_id, purpose) {
    Ok((streamed, events)) => {
      response.data = Some(streamed);
      let mut lines = vec![response_line(&response)];
      lines.extend(events.lines());
      lines
    }
    Err(error) => vec![response_line(&response_failure(
      response.id.as_deref(),
      &response.command,
      &error.to_string(),
      None,
    ))],
  }
}

impl Supervisor {
  pub(crate) async fn forward_client_command(
    &self,
    resident: &Arc<ResidentWorker>,
    command: &DaemonCommand,
    client_id: &str,
    timeout_ms: u64,
  ) -> DaemonResponse {
    let response = async {
      let (command_type, payload) = client_command_payload(command, client_id)?;
      self
        .route_command_typed(
          resident,
          command_type,
          payload,
          timeout_ms,
          RouteAdmission::ClientRequest,
        )
        .await
    }
    .await;
    response
      .unwrap_or_else(|error| response_failure(None, command.wire_name(), &error.to_string(), None))
  }

  pub(crate) async fn route_command(
    &self,
    resident: &Arc<ResidentWorker>,
    command_type: &str,
    payload: Value,
    timeout_ms: u64,
    admission: RouteAdmission,
  ) -> Result<WorkerReply> {
    let cmd_tx = {
      let guard = resident.cmd_tx.lock().await;
      guard.clone().ok_or_else(|| anyhow!(WORKER_NOT_CONNECTED))?
    };
    self
      .route_command_on(
        resident,
        cmd_tx,
        command_type,
        payload,
        timeout_ms,
        admission,
      )
      .await
  }

  pub(crate) async fn route_command_on(
    &self,
    resident: &Arc<ResidentWorker>,
    cmd_tx: mpsc::Sender<WorkerRequest>,
    command_type: &str,
    payload: Value,
    timeout_ms: u64,
    admission: RouteAdmission,
  ) -> Result<WorkerReply> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    let inflight = Arc::clone(&resident.inflight);
    let _permit = match admission {
      RouteAdmission::ClientRequest => match inflight.try_acquire_owned() {
        Ok(permit) => Some(permit),
        Err(_saturated) => {
          return Ok(WorkerReply::Typed(
            crate::backpressure::overloaded_response(command_type, &resident.worker_id),
          ));
        }
      },
      RouteAdmission::SupervisorInternal => {
        match tokio::time::timeout_at(deadline, inflight.acquire_owned()).await {
          Ok(Ok(permit)) => Some(permit),
          Ok(Err(_)) | Err(_) => return Err(anyhow!("Session worker timed out")),
        }
      }
      RouteAdmission::Control | RouteAdmission::Watch => None,
    };
    if matches!(
      admission,
      RouteAdmission::ClientRequest | RouteAdmission::Watch
    ) && resident.route_state().retired
    {
      return Err(anyhow!(WORKER_NOT_CONNECTED));
    }
    let (reply_tx, reply_rx) = oneshot::channel();
    let request_id = uuid::Uuid::new_v4().to_string();
    resident
      .pending
      .lock()
      .await
      .insert(request_id.clone(), reply_tx);
    let mut slot = ReplySlot {
      resident,
      cmd_tx: &cmd_tx,
      request_id: request_id.clone(),
      parked: false,
      watch: admission == RouteAdmission::Watch,
    };
    let request = WorkerRequest {
      request_id,
      command_type: command_type.to_string(),
      payload,
    };
    let unsent = match cmd_tx.try_send(request) {
      Ok(()) => None,
      Err(mpsc::error::TrySendError::Full(unsent)) => Some(unsent),
      Err(mpsc::error::TrySendError::Closed(_)) => {
        return Err(anyhow!(WORKER_NOT_CONNECTED));
      }
    };
    if let Some(unsent) = unsent {
      match admission {
        RouteAdmission::ClientRequest => {
          return Ok(WorkerReply::Typed(
            crate::backpressure::overloaded_response(command_type, &resident.worker_id),
          ));
        }
        RouteAdmission::SupervisorInternal | RouteAdmission::Control | RouteAdmission::Watch => {
          match tokio::time::timeout_at(deadline, cmd_tx.send(unsent)).await {
            Ok(Ok(())) => {}
            Ok(Err(_channel_closed)) => return Err(anyhow!(WORKER_NOT_CONNECTED)),
            Err(_budget_elapsed) => return Err(anyhow!("Session worker timed out")),
          }
        }
      }
    }
    slot.parked = true;
    let reply = tokio::time::timeout_at(deadline, reply_rx).await;
    slot.parked = reply.is_err();
    match reply {
      Ok(Ok(WorkerReply::Typed(response)))
        if response.error.as_deref() == Some(WORKER_NOT_CONNECTED) =>
      {
        Err(anyhow!(WORKER_NOT_CONNECTED))
      }
      Ok(Ok(reply)) => Ok(reply),
      Ok(Err(_)) => Err(anyhow!(WORKER_SOCKET_CLOSED)),
      Err(_) => Err(anyhow!("Session worker timed out")),
    }
  }

  pub(crate) async fn route_command_ready(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    command_type: &str,
    payload: Value,
    timeout_ms: u64,
    admission: RouteAdmission,
  ) -> Result<WorkerReply> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    loop {
      self.await_route_ready(resident, deadline).await?;
      let remaining_ms = deadline
        .saturating_duration_since(tokio::time::Instant::now())
        .as_millis() as u64;
      match self
        .route_command(
          resident,
          command_type,
          payload.clone(),
          remaining_ms,
          admission,
        )
        .await
      {
        Err(error) if error.to_string() == WORKER_NOT_CONNECTED => {
          if tokio::time::Instant::now() >= deadline
            || resident.route_state().retired
            || self.is_stopping(resident)
          {
            return Err(error);
          }
        }
        other => return other,
      }
    }
  }

  pub(crate) async fn route_command_typed(
    &self,
    resident: &Arc<ResidentWorker>,
    command_type: &str,
    payload: Value,
    timeout_ms: u64,
    admission: RouteAdmission,
  ) -> Result<DaemonResponse> {
    self
      .route_command(resident, command_type, payload, timeout_ms, admission)
      .await?
      .typed()
  }

  pub(crate) async fn route_command_on_typed(
    &self,
    resident: &Arc<ResidentWorker>,
    cmd_tx: mpsc::Sender<WorkerRequest>,
    command_type: &str,
    payload: Value,
    timeout_ms: u64,
    admission: RouteAdmission,
  ) -> Result<DaemonResponse> {
    self
      .route_command_on(
        resident,
        cmd_tx,
        command_type,
        payload,
        timeout_ms,
        admission,
      )
      .await?
      .typed()
  }

  pub(crate) async fn route_command_ready_typed(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    command_type: &str,
    payload: Value,
    timeout_ms: u64,
    admission: RouteAdmission,
  ) -> Result<DaemonResponse> {
    self
      .route_command_ready(resident, command_type, payload, timeout_ms, admission)
      .await?
      .typed()
  }

  async fn await_route_ready(
    &self,
    resident: &Arc<ResidentWorker>,
    deadline: tokio::time::Instant,
  ) -> Result<()> {
    let mut state = resident.route_state_watcher();
    loop {
      let current = *state.borrow_and_update();
      if current.connected && current.session_ready {
        return Ok(());
      }
      if current.retired || self.is_stopping(resident) {
        bail!(WORKER_NOT_CONNECTED);
      }
      let now = tokio::time::Instant::now();
      if now >= deadline {
        bail!("Session worker timed out");
      }
      match tokio::time::timeout_at(deadline, state.changed()).await {
        Ok(Ok(())) => {}
        Ok(Err(_)) => bail!(WORKER_NOT_CONNECTED),
        Err(_) => bail!("Session worker timed out"),
      }
    }
  }

  async fn record_attach(
    &self,
    resident: &Arc<ResidentWorker>,
    active_id: &str,
    attach: &AttachTarget<'_>,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
  ) {
    let (session_id, session_file) = {
      let descriptor = resident.descriptor.lock().await;
      (
        descriptor.root_session_id.clone(),
        descriptor.session_file.clone(),
      )
    };
    self.record_session_binding(active_id, session_id.as_deref(), session_file.as_deref());
    attached.attach(&self.session_subscribers, active_id);
    if attach.editor {
      attached.subscribe(&self.editor_subscribers, active_id);
    } else {
      attached.unsubscribe(&self.editor_subscribers, active_id);
    }
  }

  pub(crate) async fn route_client_command(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    command_id: &str,
    type_name: &str,
    raw_out: Option<&tokio::sync::mpsc::Sender<(Vec<Outbound>, bool)>>,
  ) -> (Vec<Value>, bool) {
    let failure = |message: &str| {
      local_reply(&response_failure(
        Some(command_id),
        type_name,
        message,
        None,
      ))
    };
    let delete_failure =
      |error: anyhow::Error| failure(&format!("Failed to delete RLM subagent: {error:#}"));
    let success = || local_reply(&response_success(Some(command_id), type_name, None));
    let attach = attach_target(command);
    let Some(selector) = command.active_session_id() else {
      return failure(&format!(
        "Supervisor cannot route daemon command: {type_name}"
      ));
    };
    let rlm_ledger_delete = match command {
      DaemonCommand::Kill { rest, .. } => rest
        .get("rlmLedgerDelete")
        .and_then(Value::as_str)
        .and_then(crate::rlm_ledger::RlmLedgerDeleteReason::from_wire)
        .map(|reason| (reason, rest.get("rlmChildId").and_then(Value::as_str))),
      _ => None,
    };
    let mut rebound_to: Option<String> = None;
    let resident = match self.registry.resolve(selector).await {
      Ok(resident) => resident,
      Err(_) => {
        if let Some(resident) = self.binding_target(selector).await {
          if matches!(command, DaemonCommand::Detach { .. }) {
            attached.unsubscribe(&self.editor_subscribers, selector);
            attached.detach(&self.session_subscribers, selector);
            return success();
          }
          rebound_to = Some(self.rebind_connection(selector, &resident, attached).await);
          resident
        } else {
          if let Some((reason, child_id)) = &rlm_ledger_delete {
            if let Err(error) = self
              .tombstone_saved_rlm_child(selector, *child_id, *reason)
              .await
            {
              return delete_failure(error);
            }
            return success();
          }
          if !matches!(
            command,
            DaemonCommand::Prompt { .. }
              | DaemonCommand::PromptAndWait { .. }
              | DaemonCommand::Steer { .. }
              | DaemonCommand::FollowUp { .. }
              | DaemonCommand::Attach { .. }
              | DaemonCommand::Reattach { .. }
              | DaemonCommand::Rename { .. }
              | DaemonCommand::WaitForIdle { .. }
          ) {
            return failure(&format!("Unknown active session: {selector}"));
          }
          let script = attach
            .as_ref()
            .and_then(|target| target.recovery_config)
            .and_then(|config| config.get("script"))
            .and_then(Value::as_str);
          match self.wake_saved_session(selector, script).await {
            WakeRoute::Woken(resident) => {
              rebound_to = Some(self.rebind_connection(selector, &resident, attached).await);
              resident
            }
            WakeRoute::Fallthrough(message) => return failure(&message),
          }
        }
      }
    };
    let rebound_reattach = rebound_to.is_some()
      && attach
        .as_ref()
        .is_some_and(|target| target.purpose == SnapshotPurpose::Replacement);
    let plain_kill = match command {
      DaemonCommand::Kill { rest, .. } => {
        let no_marker = !rest.contains_key("rlmCloseReason");
        let is_child = {
          let descriptor = resident.descriptor.lock().await;
          is_rlm_child(&descriptor)
        };
        no_marker || !is_child
      }
      _ => false,
    };
    if plain_kill {
      if let Err(error) = self
        .persist_stop_tombstone(&resident, crate::stop_cleanup::StopIntent::Archive)
        .await
      {
        return failure(&format!("Failed to persist the session stop: {error:#}"));
      }
    }
    if let Some((reason, child_id)) = &rlm_ledger_delete {
      if let Err(error) = self
        .tombstone_rlm_child(&resident, *child_id, *reason)
        .await
      {
        return delete_failure(error);
      }
    }
    let (timeout, admission) = client_route(command);
    let (worker_command, mut payload) = match client_command_payload(command, client_id) {
      Ok(payload) => payload,
      Err(error) => return failure(&error.to_string()),
    };
    let mut worker_command = worker_command;
    if let Some(current) = &rebound_to {
      payload["activeSessionId"] = json!(current);
      if rebound_reattach {
        worker_command = "attach";
      }
    }
    let response = match command {
      DaemonCommand::Rename { name, .. } | DaemonCommand::SetSessionName { name, .. } => {
        match self.live_session_name_scope(&resident.worker_id, name.trim().to_string()) {
          Ok(scope) => self
            .with_session_name_reservation(
              &scope,
              self.route_command_ready(&resident, worker_command, payload, timeout, admission),
            )
            .await
            .unwrap_or_else(|error| Err(anyhow!(error))),
          Err(error) => Err(anyhow!(error)),
        }
      }
      _ => {
        let routed =
          self.route_command_ready(&resident, worker_command, payload, timeout, admission);
        let Some(response) = attached.unless_requester_gone(routed, admission).await else {
          return (Vec::new(), false);
        };
        response
      }
    };
    let client_wants_chunked = attach
      .as_ref()
      .is_some_and(|attach| wants_chunked(&attach.client_capabilities));
    let echo = if rebound_reattach {
      SpliceEcho::Reattach
    } else {
      SpliceEcho::Worker
    };
    let typed_needed = client_wants_chunked
      || matches!(
        command,
        DaemonCommand::Detach { .. }
          | DaemonCommand::SubscribeStateTree { .. }
          | DaemonCommand::Kill { .. }
          | DaemonCommand::Rename { .. }
          | DaemonCommand::SetSessionName { .. }
          | DaemonCommand::CronAdd {
            promote_owned_session: Some(true),
            ..
          }
          | DaemonCommand::HeartbeatSet {
            promote_owned_session: Some(true),
            ..
          }
      );
    match (response, raw_out) {
      (Ok(WorkerReply::Relayed(relay)), Some(out))
        if !typed_needed
          && (attach.is_none()
            || (relay.success.is_some() && relay.active_session_id.is_some()))
          && echo.splices(&relay.payload) =>
      {
        let line = spliced_client_line(command_id, echo, relay.payload);
        if let (Some(attach), Some(true), Some(active_id)) =
          (&attach, relay.success, relay.active_session_id.as_deref())
        {
          self
            .record_attach(&resident, active_id, attach, attached)
            .await;
        }
        let _ = out.send((vec![Outbound::Raw(line)], false)).await;
        (Vec::new(), false)
      }
      (Ok(reply), _) => {
        let mut response = reply.typed().unwrap_or_else(|_| {
          response_failure(Some(command_id), type_name, "invalid worker response", None)
        });
        response.id = Some(command_id.to_owned());
        if rebound_reattach {
          response.command = type_name.to_owned();
        }
        if let Some(attach) = &attach {
          if response.success {
            if let Some(mut data) = response.data.take() {
              let active_id = data
                .get("activeSessionId")
                .and_then(Value::as_str)
                .map_or_else(|| resident.worker_id.clone(), str::to_string);
              self
                .record_attach(&resident, &active_id, attach, attached)
                .await;
              if let Some(client) = data.get_mut("client") {
                client["capabilities"] = json!(attach.client_capabilities);
              }
              if client_wants_chunked {
                return (
                  streamed_attach_lines(response, data, &active_id, attach.purpose),
                  false,
                );
              }
              response.data = Some(data);
            }
          }
          return local_reply(&response);
        }
        if let DaemonCommand::Detach { .. } = command {
          if response.success {
            attached.unsubscribe(&self.editor_subscribers, &resident.worker_id);
            attached.detach(&self.session_subscribers, &resident.worker_id);
          }
        }
        if let DaemonCommand::Kill { rest, .. } = command {
          let stopped = if plain_kill {
            Some(self.finish_plain_kill_stop(&resident, rest).await)
          } else if response.success {
            Some(self.stop_worker(&resident).await.inspect_err(|error| {
                            self.log_line(&format!(
                                "session worker {} stop after kill failed: {error:#}; the tombstoned descriptor holds the stop for the next boot",
                                resident.worker_id
                            ));
                        }))
          } else {
            None
          };
          if let Some(Ok(outcome)) = stopped {
            let mut data = response.data.take().unwrap_or_else(|| json!({}));
            if let Some(object) = data.as_object_mut() {
              object.insert("stopOutcome".to_string(), json!(outcome));
            }
            response.data = Some(data);
          }
        }
        if let DaemonCommand::Rename { name, .. } | DaemonCommand::SetSessionName { name, .. } =
          command
        {
          if response.success {
            let descriptor = resident.descriptor.lock().await;
            let is_child = is_rlm_child(&descriptor);
            let session_file = descriptor.session_file.clone();
            drop(descriptor);
            if is_child {
              if let Some(session_file) = session_file {
                if let Ok(ledger) = self.rlm_spawn_ledger_for(None).await {
                  if let Err(error) = ledger.append_rename_by_child_path(&session_file, name) {
                    self.log_line(&format!("failed to append RLM ledger rename: {error:#}"));
                  }
                }
              }
            }
          }
        }
        local_reply(&response)
      }
      (Err(error), _) => {
        if let DaemonCommand::Kill { rest, .. } = command {
          let stopped = if plain_kill {
            self.finish_plain_kill_stop(&resident, rest).await
          } else {
            self.stop_worker(&resident).await
          };
          if let Ok(outcome @ (StopOutcome::Settled | StopOutcome::ForcedEffectsUnknown)) = stopped
          {
            return local_reply(&response_success(
              Some(command_id),
              type_name,
              Some(json!({ "stopOutcome": outcome })),
            ));
          }
        }
        failure(&error.to_string())
      }
    }
  }

  pub(super) async fn wake_saved_session(
    self: &Arc<Self>,
    selector: &str,
    script: Option<&str>,
  ) -> WakeRoute {
    let resolve_error = anyhow!("Unknown active session: {selector}");
    match self
      .wake_saved_target(&resolve_error, selector, None, None, script)
      .await
    {
      crate::messaging::WakeOutcome::Woken(resident) => WakeRoute::Woken(resident),
      crate::messaging::WakeOutcome::Unknown => self
        .wake_roster_session(selector)
        .await
        .unwrap_or_else(|| WakeRoute::Fallthrough(resolve_error.to_string())),
      crate::messaging::WakeOutcome::Failed(message) => WakeRoute::Fallthrough(message),
    }
  }

  async fn wake_roster_session(self: &Arc<Self>, selector: &str) -> Option<WakeRoute> {
    let (session_file, depth, child_id) = {
      let roster = self.roster.lock().unwrap();
      let row = roster.by_active_session_id(selector)?;
      (
        row
          .summary
          .get("sessionFile")
          .and_then(Value::as_str)?
          .to_string(),
        row
          .summary
          .get("rlmDepth")
          .and_then(Value::as_u64)
          .unwrap_or_default(),
        row
          .summary
          .get("agentId")
          .and_then(Value::as_str)
          .unwrap_or_default()
          .to_string(),
      )
    };
    if let Some(resident) = self.registry.find_by_session_file(&session_file).await {
      return Some(WakeRoute::Woken(resident));
    }
    let create = DaemonCommand::Create {
      id: None,
      session_path: Some(session_file.clone()),
      continue_recent: Some(false),
      no_session: None,
      name: None,
      config: Some(json!({ "rlmDepth": depth })),
      runtime_metadata: Some(json!({ "rlmChildId": child_id })),
      lifecycle: None,
      env: None,
      launch_env: None,
      rest: serde_json::Map::default(),
    };
    match self.launch_revival_wake(create, &session_file).await {
      crate::messaging::WakeOutcome::Woken(resident) => Some(WakeRoute::Woken(resident)),
      crate::messaging::WakeOutcome::Failed(message) => Some(WakeRoute::Fallthrough(message)),
      crate::messaging::WakeOutcome::Unknown => None,
    }
  }

  pub(super) async fn tombstone_saved_rlm_child(
    self: &Arc<Self>,
    selector: &str,
    child_id: Option<&str>,
    reason: crate::rlm_ledger::RlmLedgerDeleteReason,
  ) -> anyhow::Result<()> {
    let ledger = self
      .rlm_spawn_ledger_for(None)
      .await
      .with_context(|| "resolve the spawn ledger sessions dir".to_string())?;
    let edges = ledger
      .live_edges()
      .with_context(|| "read the spawn ledger edges".to_string())?;
    let mut resolved = None;
    for edge in edges {
      if child_id.is_some_and(|id| edge.child_id != id) {
        continue;
      }
      let stem = std::path::Path::new(&edge.child)
        .file_stem()
        .map_or_default(|name| name.to_string_lossy());
      if stem == selector {
        resolved = Some(edge);
        break;
      }
      if child_id.is_some() {
        resolved = Some(edge);
      }
    }
    let Some(edge) = resolved else {
      anyhow::bail!("stopped RLM subagent \"{selector}\" is not in the spawn ledger");
    };
    let child_id = edge.child_id;
    let session_file = edge.child;
    ledger
      .append_delete(&child_id, &session_file, reason)
      .with_context(|| format!("tombstone RLM subagent {child_id}"))?;
    let sessions_dir = crate::paths::sessions_dir(&self.options.agent_dir)
      .with_context(|| "resolve the sessions dir for the delete finalize".to_string())?;
    let live = self.live_session_files().await;
    if self
      .registry
      .find_by_session_file(&session_file)
      .await
      .is_some()
    {
      return Ok(());
    }
    crate::stop_cleanup::finalize_archived_stop(
      &self.options.agent_dir,
      &sessions_dir,
      std::path::Path::new(&session_file),
      &live,
    );
    self
      .capture_deleted_child_usage(&session_file, &child_id)
      .await;
    crate::saved_session_commands::remove_session_artifacts(std::path::Path::new(&session_file));
    let changed = self.refresh_deleted_descendant_usage().await;
    let canonical = crate::lease::canonical_session_path(std::path::Path::new(&session_file))
      .to_string_lossy()
      .to_string();
    let removed: Vec<String> = {
      let mut roster = self.roster.lock().unwrap();
      let agent_id = roster
        .by_session_file(&canonical)
        .map(|row| row.agent_id.clone());
      if let Some(agent_id) = &agent_id {
        roster.delete(agent_id);
      }
      agent_id.into_iter().collect()
    };
    self.push_roster_update(changed, removed);
    Ok(())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpliceEcho {
  Worker,
  Reattach,
}

impl SpliceEcho {
  fn heads(self) -> (&'static [u8], &'static [u8]) {
    match self {
      SpliceEcho::Worker => (b"{", b""),
      SpliceEcho::Reattach => (
        b"{\"type\":\"response\",\"command\":\"attach\"",
        b"\"type\":\"response\",\"command\":\"reattach\"",
      ),
    }
  }

  fn splices(self, payload: &[u8]) -> bool {
    payload.starts_with(b"{\"type\":\"response\"") && payload.starts_with(self.heads().0)
  }
}

pub(crate) fn spliced_client_line(
  command_id: &str,
  echo: SpliceEcho,
  mut worker_payload: Vec<u8>,
) -> Vec<u8> {
  let mut head = Vec::with_capacity(command_id.len() + 48);
  head.extend_from_slice(b"{\"id\":");
  serde_json::to_writer(&mut head, command_id).expect("a command id serializes");
  head.push(b',');
  let (worker_head, client_head) = echo.heads();
  head.extend_from_slice(client_head);
  worker_payload.splice(..worker_head.len(), head);
  worker_payload.push(b'\n');
  worker_payload
}

#[cfg(test)]
mod route_class_tests {
  use super::{
    client_route, DaemonCommand, RouteAdmission, ROUTE_TIMEOUT_MS, WORKER_REQUEST_TIMEOUT_MS,
  };
  use serde_json::json;

  fn command(wire: serde_json::Value) -> DaemonCommand {
    serde_json::from_value(wire).expect("a wire command")
  }

  #[test]
  fn a_session_command_prompt_routes_like_the_compact_command() {
    let compact = command(json!({
        "type": "prompt", "activeSessionId": "s", "message": "/compact focus",
    }));
    assert_eq!(
      client_route(&compact),
      (WORKER_REQUEST_TIMEOUT_MS, RouteAdmission::Watch)
    );
    let compact_command = command(json!({ "type": "compact", "activeSessionId": "s" }));
    assert_eq!(client_route(&compact_command), client_route(&compact));
    for model_prompt in [
      json!({ "type": "prompt", "activeSessionId": "s", "message": "compact this" }),
      json!({
          "type": "prompt", "activeSessionId": "s", "message": "/compact",
          "images": [{ "type": "image", "data": "AA==", "mimeType": "image/png" }],
      }),
    ] {
      let prompt = command(model_prompt);
      assert_eq!(
        client_route(&prompt),
        (ROUTE_TIMEOUT_MS, RouteAdmission::ClientRequest),
        "{prompt:?}"
      );
    }
  }
}

#[cfg(test)]
mod splice_tests {
  use super::{response_line, spliced_client_line, DaemonResponse, SpliceEcho};
  use serde_json::json;

  fn worker_attach_payload() -> Vec<u8> {
    crate::protocol::response_line_bytes(&DaemonResponse {
      id: None,
      command: "attach".to_string(),
      success: true,
      data: Some(json!({
          "protocol": { "name": "eukhe.daemon", "version": 7 },
          "activeSessionId": "s1",
          "snapshot": {
              "messages": [{ "role": "user", "content": "\"command\":\"attach\" é", "timestamp": 1.5 }],
          },
          "lastEventSequence": 5,
      })),
      error: None,
      error_info: None,
    })
  }

  fn typed_line(payload: &[u8], command_id: &str, command: &str) -> Vec<u8> {
    let mut response: DaemonResponse = serde_json::from_slice(payload).expect("a response");
    response.id = Some(command_id.to_string());
    response.command = command.to_string();
    let mut line = serde_json::to_vec(&response_line(&response)).expect("a line");
    line.push(b'\n');
    line
  }

  #[test]
  fn a_spliced_line_is_the_typed_line() {
    let payload = worker_attach_payload();
    for (echo, command) in [
      (SpliceEcho::Worker, "attach"),
      (SpliceEcho::Reattach, "reattach"),
    ] {
      assert!(echo.splices(&payload));
      assert_eq!(
        spliced_client_line("r1", echo, payload.clone()),
        typed_line(&payload, "r1", command)
      );
    }
  }

  #[test]
  fn only_a_response_line_splices() {
    let prompt = br#"{"type":"response","command":"prompt","success":true}"#;
    assert!(SpliceEcho::Worker.splices(prompt));
    assert!(!SpliceEcho::Reattach.splices(prompt));
    assert!(!SpliceEcho::Worker.splices(br#"{"id":"w1","type":"response"}"#));
  }
}

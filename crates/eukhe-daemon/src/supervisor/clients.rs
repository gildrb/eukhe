use super::{
  broadcast, current_protocol_info, daemon_closing_shutdown_event, json, local_reply,
  parse_supervisor_command_line, response_failure, response_line, response_success, subscribers,
  util, Arc, AsyncBufReadExt, AsyncWriteExt, BufReader, ClientRouting, DaemonCommand,
  DaemonOutbound, DaemonRuntimeIdentity, Duration, EnvelopeParseError, Map, Ordering, Outbound,
  ResidentWorker, Result, RouteAdmission, Supervisor, TransportStream, TypedCreateRejection, Value,
  DAEMON_APP_VERSION, DAEMON_SCHEMA_ID, DAEMON_SCHEMA_REVISION, ROUTE_TIMEOUT_MS,
};

/// TS `OWNED_WORKER_DISCONNECT_GRACE_MS`: how long a client-owned worker
/// keeps running after its owner's last connection closes.
const OWNED_WORKER_DISCONNECT_GRACE: Duration = Duration::from_secs(30);

/// The fields an unparsable line still carries for the failure echo: the
/// request id (TS `salvageDaemonCommandId`) and the command type (bare
/// commands carry the type at the top level; envelopes nest it). One parse
/// answers both.
fn salvage_failure_fields(line: &str) -> (Option<String>, Option<String>) {
  let Ok(value) = serde_json::from_str::<Value>(line) else {
    return (None, None);
  };
  let id = value.get("id").and_then(Value::as_str).map(str::to_string);
  let command_type = value
    .get("command")
    .unwrap_or(&value)
    .get("type")
    .and_then(Value::as_str)
    .map(str::to_string);
  (id, command_type)
}

async fn write_line<W: AsyncWriteExt + Unpin>(writer: &mut W, value: &Value) -> Result<()> {
  let mut line = serde_json::to_string(value)?;
  line.push('\n');
  write_raw_line(writer, line.as_bytes()).await
}

/// Write one pre-serialized client line (the byte relay's raw form already
/// carries its trailing newline).
async fn write_raw_line<W: AsyncWriteExt + Unpin>(writer: &mut W, line: &[u8]) -> Result<()> {
  writer.write_all(line).await?;
  writer.flush().await?;
  Ok(())
}

pub(crate) fn client_command_payload(
  command: &DaemonCommand,
  client_id: &str,
) -> Result<(&'static str, Value)> {
  let type_name = command.wire_name();
  let mut payload = serde_json::to_value(command)?;
  payload["clientId"] = json!(client_id);
  if let DaemonCommand::Attach { capabilities, .. } | DaemonCommand::Reattach { capabilities, .. } =
    command
  {
    payload["capabilities"] = json!(["attach_snapshot", "event_sequence", "slim_attach"]);
    payload["clientCapabilities"] = json!(crate::snapshot_stream::attach_client_capabilities(
      capabilities.as_deref()
    ));
  }
  // Create carries its fields under `config`; the worker reads them flat.
  if let Some(config) = payload
    .as_object_mut()
    .and_then(|object| object.remove("config"))
  {
    if let Some(config) = config.as_object() {
      for (key, value) in config {
        payload[key.clone()] = value.clone();
      }
    }
  }
  Ok((type_name, payload))
}

/// Preserve the borrowed frame unless at least one row actually needs removal.
fn retain_roster_rows(
  payload: &mut std::borrow::Cow<'_, Value>,
  field: &str,
  mut keep: impl FnMut(&Value) -> bool,
) {
  let Some(rows) = payload.get(field).and_then(Value::as_array) else {
    return;
  };
  let Some(first_stale) = rows.iter().position(|row| !keep(row)) else {
    return;
  };
  // The clone preserves the array just inspected; rows before first_stale
  // already passed the predicate while the roster lock was held.
  if let Some(rows) = payload
    .to_mut()
    .get_mut(field)
    .and_then(Value::as_array_mut)
  {
    let mut index = 0;
    rows.retain(|row| {
      let retain = index < first_stale || (index > first_stale && keep(row));
      index += 1;
      retain
    });
  }
}

impl Supervisor {
  /// Dispatch may wait for membership, but only the connection's ordered
  /// writer chooses the snapshot. Changes during that wait are included;
  /// later pushes cannot overtake the response on this socket.
  fn prepare_roster_response(&self, value: &mut Value, subscribed: &mut bool) {
    if value.get("type").and_then(Value::as_str) != Some("response")
      || value.get("success").and_then(Value::as_bool) != Some(true)
    {
      return;
    }
    match value.get("command").and_then(Value::as_str) {
      Some("roster_subscribe") => {
        value["data"] = json!({ "roster": self.roster.lock().unwrap().entries() });
        *subscribed = true;
      }
      Some("roster_unsubscribe") => *subscribed = false,
      _ => {}
    }
  }

  /// The event ring can contain pushes older than the snapshot just written.
  /// Replay only identities the store still holds, and only removals still
  /// absent there. No per-connection backlog or tombstone cache is needed.
  fn current_roster_push<'a>(&self, payload: &'a Value) -> Option<std::borrow::Cow<'a, Value>> {
    let mut payload = std::borrow::Cow::Borrowed(payload);
    let roster = self.roster.lock().unwrap();
    retain_roster_rows(&mut payload, "changed", |entry| {
      let Some(id) = entry.get("agentId").and_then(Value::as_str) else {
        return false;
      };
      roster
        .get(id)
        .is_some_and(|current| serde_json::to_value(current).as_ref().ok() == Some(entry))
    });
    retain_roster_rows(&mut payload, "removed", |id| {
      id.as_str().is_some_and(|id| roster.get(id).is_none())
    });
    let empty = |key| {
      payload
        .get(key)
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
    };
    if empty("changed") && empty("removed") && payload.get("resync") != Some(&Value::Bool(true)) {
      return None;
    }
    Some(payload)
  }

  /// Start the stop pass when this connection owns an accepted shutdown.
  /// A failed event write or a disconnect in the response window must not
  /// strand the stop pass; a non-owner connection must not preempt the
  /// acknowledgement. An already-completed stop needs no further start.
  async fn ensure_shutdown_if_owner(self: &Arc<Self>, connection_id: &str) {
    let is_shutdown_owner = self.shutdown_owner.lock().unwrap().as_deref() == Some(connection_id);
    if is_shutdown_owner {
      self.ensure_shutdown_started().await;
    }
  }

  /// Register the connection, serve it, then deregister and arm the
  /// owner-disconnect cleanup (TS socket `cleanup`) on every exit path.
  pub(crate) async fn handle_client(
    self: Arc<Self>,
    stream: Box<dyn TransportStream>,
  ) -> Result<()> {
    let connection_id = util::new_display_id();
    let effective_client_id = Arc::new(std::sync::Mutex::new(connection_id.clone()));
    self
      .client_connections
      .lock()
      .unwrap()
      .insert(connection_id.clone(), Arc::clone(&effective_client_id));
    let served = Arc::clone(&self)
      .serve_client(
        stream,
        connection_id.clone(),
        Arc::clone(&effective_client_id),
      )
      .await;
    self
      .client_connections
      .lock()
      .unwrap()
      .remove(&connection_id);
    self.provider_admission.close_connection(&connection_id);
    // The headless parents this connection registered left with it.
    self.headless_connection_closed(&connection_id).await;
    let owner = effective_client_id.lock().unwrap().clone();
    self.schedule_owned_worker_cleanup_for_client(&owner).await;
    served
  }

  async fn serve_client(
    self: Arc<Self>,
    stream: Box<dyn TransportStream>,
    connection_id: String,
    effective_client_id: Arc<std::sync::Mutex<String>>,
  ) -> Result<()> {
    let (reader, mut writer) = stream.split();
    let agent_dir = self.options.agent_dir.clone();
    let factory_capabilities = tokio::task::spawn_blocking(move || {
      crate::factory_activity::advertised_server_capabilities(&agent_dir)
    })
    .await
    .map_err(|error| anyhow::anyhow!("the factory settings read failed: {error:#}"))?;
    let hello = DaemonOutbound::DaemonHello {
      socket_path: self.options.socket_path.to_string_lossy().to_string(),
      protocol: current_protocol_info(),
      schema_id: Some(DAEMON_SCHEMA_ID.to_string()),
      schema_revision: Some(DAEMON_SCHEMA_REVISION),
      app_version: Some(DAEMON_APP_VERSION.to_string()),
      runtime: Some(DaemonRuntimeIdentity {
        build_id: eukhe_build_info::DAEMON_BUILD_ID.to_string(),
        executable_path: std::env::current_exe()
          .map_or_default(|p| p.to_string_lossy().to_string()),
        entrypoint_path: None,
        launcher_path: None,
      }),
      supervisor_generation: Some(format!("sup:{}", std::process::id())),
      supervisor_pid: Some(u64::from(std::process::id())),
      supervisor_owner_token: Some(uuid::Uuid::new_v4().to_string()),
      supervisor_process_start_id: crate::protocol::process_start_id(std::process::id()),
      supervisor_socket_path: Some(self.options.socket_path.to_string_lossy().to_string()),
      client_id: connection_id.clone(),
      server_capabilities: factory_capabilities,
      rest: Map::default(),
    };
    write_line(&mut writer, &serde_json::to_value(&hello)?).await?;

    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    let mut events = self.events.subscribe();
    let (targeted_tx, mut targeted_rx) = tokio::sync::mpsc::channel::<subscribers::EventLine>(
      crate::backpressure::TARGETED_EVENT_QUEUE_CAPACITY,
    );
    let tree_subscriptions =
      subscribers::ClientSubscriptions::new(connection_id.clone(), targeted_tx.clone());
    let attached = subscribers::ClientSubscriptions::new(connection_id.clone(), targeted_tx);
    // Only the writer loop owns subscription state: membership becomes active
    // at its snapshot response, never while a dispatch is still preparing it.
    let mut roster_subscribed = false;
    // Per-connection pause-lease state (wave b8): the connection id
    // lease keys embed, the detach epoch, and the detaching sessions.
    let connection = Arc::new(crate::input_pause_lease::ClientConnectionState::new());
    let (dispatch_tx, mut dispatch_rx) = tokio::sync::mpsc::channel::<(Vec<Outbound>, bool)>(
      crate::backpressure::CLIENT_OUTBOUND_CAPACITY,
    );
    let dispatch_slots = Arc::new(tokio::sync::Semaphore::new(
      crate::backpressure::CLIENT_DISPATCH_CONCURRENCY,
    ));
    loop {
      line.clear();
      tokio::select! {
          biased;
          read = reader.read_line(&mut line), if dispatch_slots.available_permits() > 0 => {
              let Ok(read) = read else { break };
              if read == 0 {
                  break;
              }
              let trimmed = line.trim().to_string();
              if trimmed.is_empty() {
                  continue;
              }
              let dispatch_slot = Arc::clone(&dispatch_slots)
                  .try_acquire_owned()
                  .expect("the read arm's guard held a dispatch slot");
              let supervisor = Arc::clone(&self);
              let effective_client_id = Arc::clone(&effective_client_id);
              let attached = Arc::clone(&attached);
              let tree_subscriptions = Arc::clone(&tree_subscriptions);
              let connection = Arc::clone(&connection);
              let dispatch_tx = dispatch_tx.clone();
              let stream_tx = dispatch_tx.clone();
              let connection_id = connection_id.clone();
              tokio::spawn(async move {
                  let (lines, stop) = supervisor
                      .dispatch_client(
                          &trimmed,
                          &effective_client_id,
                          &attached,
                          &tree_subscriptions,
                          &connection,
                          &connection_id,
                          &stream_tx,
                      )
                      .await;
                  if dispatch_tx.send((lines, stop)).await.is_err() && stop {
                      supervisor.ensure_shutdown_if_owner(&connection_id).await;
                  }
                  drop(dispatch_slot);
              });
          }
          targeted = targeted_rx.recv() => {
              if let Some(line) = targeted {
                  if let Err(error) = write_raw_line(&mut writer, &line).await {
                      self.ensure_shutdown_if_owner(&connection_id).await;
                      return Err(error);
                  }
              } else {
                  break;
              }
          }
          dispatched = dispatch_rx.recv() => {
              let Some((lines, stop)) = dispatched else { break };
              for mut outbound in lines {
                  let written = match &mut outbound {
                      Outbound::Line(value) => {
                          self.prepare_roster_response(value, &mut roster_subscribed);
                          write_line(&mut writer, value).await
                      }
                      Outbound::Raw(line) => write_raw_line(&mut writer, line).await,
                  };
                  if let Err(error) = written {
                      // A failed response write must not strand the
                      // shutdown: the stop pass still has to run.
                      if stop {
                          self.ensure_shutdown_started().await;
                      }
                      return Err(error);
                  }
              }
              if stop {
                  self.ensure_shutdown_started().await;
                  break;
              }
          }
          event = events.recv() => {
              match event {
                  Ok((routing, payload)) => {
                      let deliver = match &routing {
                          ClientRouting::Broadcast => true,
                          ClientRouting::BroadcastExcept {
                              connection_id: excluded,
                          } => excluded.as_str() != connection_id.as_str(),
                          ClientRouting::RosterSubscribers => roster_subscribed,
                      };
                      let payload = match (&routing, deliver) {
                          (_, false) => None,
                          (ClientRouting::RosterSubscribers, true) => {
                              self.current_roster_push(&payload)
                          }
                          (_, true) => Some(std::borrow::Cow::Borrowed(payload.as_ref())),
                      };
                      if let Some(payload) = payload {
                          if let Err(error) = write_line(&mut writer, &payload).await {
                              self.ensure_shutdown_if_owner(&connection_id).await;
                              return Err(error);
                          }
                      }
                  }
                  Err(broadcast::error::RecvError::Lagged(skipped)) => {
                      self.log_line(&format!(
                          "client {connection_id} lagged on the event ring: {skipped} events dropped"
                      ));
                  }
                  Err(broadcast::error::RecvError::Closed) => break,
              }
          }
      }
    }
    self.ensure_shutdown_if_owner(&connection_id).await;
    attached.detach_all(&self.editor_subscribers);
    attached.detach_all(&self.session_subscribers);
    tree_subscriptions.detach_all(&self.state_tree_subscribers);
    let attached_sessions = attached.session_ids();
    for active_session_id in &attached_sessions {
      if let Ok(resident) = self.registry.resolve(active_session_id).await {
        let payload =
          json!({ "type": "detach", "clientId": effective_client_id.lock().unwrap().clone() });
        let _ = self
          .route_command_typed(
            &resident,
            "detach",
            payload,
            ROUTE_TIMEOUT_MS,
            RouteAdmission::SupervisorInternal,
          )
          .await;
      }
    }
    self.release_all_client_pauses(&connection).await;
    connection.prompt_admissions.cancel_all_waiting();
    Ok(())
  }

  /// Whether any live connection still speaks for `client_id` (one
  /// process may hold several connections).
  fn client_connected(&self, client_id: &str) -> bool {
    self
      .client_connections
      .lock()
      .unwrap()
      .values()
      .any(|effective| *effective.lock().unwrap() == client_id)
  }

  /// TS `scheduleOwnedWorkerCleanupForClient`.
  async fn schedule_owned_worker_cleanup_for_client(self: &Arc<Self>, client_id: &str) {
    for resident in self.registry.list().await {
      let owner = resident.descriptor.lock().await.owner_client_id.clone();
      if owner.as_deref() == Some(client_id) {
        self.schedule_owned_worker_cleanup(&resident).await;
      }
    }
  }

  /// Stop a client-owned worker [`OWNED_WORKER_DISCONNECT_GRACE`] after
  /// its owner's last connection closed (TS `scheduleOwnedWorkerCleanup`).
  /// A later arm replaces a pending timer; an owner connected at expiry
  /// keeps the worker.
  pub(super) async fn schedule_owned_worker_cleanup(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
  ) {
    let owner = resident.descriptor.lock().await.owner_client_id.clone();
    let Some(owner) = owner else { return };
    if self.client_connected(&owner) {
      return;
    }
    let supervisor = Arc::clone(self);
    let timer_resident = Arc::clone(resident);
    let deadline = tokio::time::Instant::now() + OWNED_WORKER_DISCONNECT_GRACE;
    let task = tokio::spawn(async move {
      tokio::time::sleep_until(deadline).await;
      {
        let mut slot = timer_resident.owner_cleanup.lock().unwrap();
        if slot.as_ref().map(tokio::task::AbortHandle::id) != Some(tokio::task::id()) {
          return;
        }
        slot.take();
      }
      if supervisor.shutting_down.load(Ordering::SeqCst) {
        return;
      }
      if supervisor.client_connected(&owner) {
        return;
      }
      if timer_resident
        .descriptor
        .lock()
        .await
        .owner_client_id
        .as_deref()
        != Some(owner.as_str())
      {
        return;
      }
      // Skip if the worker was stopped or replaced since the arm.
      let Some(current) = supervisor.registry.get(&timer_resident.worker_id).await else {
        return;
      };
      if !Arc::ptr_eq(&current, &timer_resident) {
        return;
      }
      // Descriptor and registry reads can yield while the owner
      // reconnects. Recheck immediately before claiming the stop.
      if supervisor.client_connected(&owner) {
        return;
      }
      (supervisor.stop_worker(&timer_resident).await).map_or_else(
        |error| {
          supervisor.log_line(&format!(
            "could not clean up client-owned worker {}: {error:#}",
            timer_resident.worker_id
          ));
        },
        |_outcome| {
          supervisor.log_line(&format!(
            "stopped client-owned worker {} after its owner {owner} disconnected",
            timer_resident.worker_id
          ));
        },
      );
    });
    let previous = resident
      .owner_cleanup
      .lock()
      .unwrap()
      .replace(task.abort_handle());
    if let Some(previous) = previous {
      previous.abort();
    }
  }

  /// Handle one client command line: returns outbound lines in order and
  /// whether this client connection should stop.
  #[allow(clippy::too_many_arguments)]
  async fn dispatch_client(
    self: &Arc<Self>,
    line: &str,
    effective_client_id: &Arc<std::sync::Mutex<String>>,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    tree_subscriptions: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    connection: &Arc<crate::input_pause_lease::ClientConnectionState>,
    connection_id: &str,
    stream: &tokio::sync::mpsc::Sender<(Vec<Outbound>, bool)>,
  ) -> (Vec<Outbound>, bool) {
    let envelope = match parse_supervisor_command_line(line) {
      Ok(envelope) => envelope,
      Err(error) => {
        let (id, salvaged_type) = salvage_failure_fields(line);
        let type_name = if matches!(
          error,
          EnvelopeParseError::UnknownCommand(_) | EnvelopeParseError::Invalid(_)
        ) {
          salvaged_type.as_deref().unwrap_or("parse")
        } else {
          "parse"
        };
        return (
          vec![Outbound::Line(response_line(&response_failure(
            id.as_deref(),
            type_name,
            &error.to_string(),
            None,
          )))],
          false,
        );
      }
    };
    let command_id = envelope.id.clone();
    let request_client_id = envelope
      .client_id
      .clone()
      .unwrap_or_else(|| effective_client_id.lock().unwrap().clone());
    if let Some(client_id) = envelope.client_id.clone() {
      *effective_client_id.lock().unwrap() = client_id;
    }
    let admission = match connection
      .prompt_admissions
      .register_prompt(&envelope.command)
    {
      Ok(route) => route,
      Err(error) => {
        return (
          vec![Outbound::Line(response_line(&response_failure(
            Some(&command_id),
            "parse",
            &error.to_string(),
            None,
          )))],
          false,
        );
      }
    };
    let type_name = envelope.command.wire_name().to_string();
    if self.shutting_down.load(Ordering::SeqCst) {
      return (
        vec![Outbound::Line(response_line(&response_failure(
          Some(&command_id),
          &type_name,
          "Supervisor is shutting down",
          None,
        )))],
        false,
      );
    }
    let outcome = if let Some(route) = admission {
      let client_id = effective_client_id.lock().unwrap().clone();
      self
        .route_prompt_with_admission(
          route,
          &envelope.command,
          &client_id,
          attached,
          command_id,
          type_name,
        )
        .await
    } else {
      self
        .execute_parsed_command(
          &envelope.command,
          effective_client_id,
          &request_client_id,
          attached,
          tree_subscriptions,
          connection,
          connection_id,
          command_id,
          type_name,
          stream,
        )
        .await
    };
    (
      outcome
        .0
        .into_iter()
        .map(Outbound::Line)
        .collect::<Vec<_>>(),
      outcome.1,
    )
  }
  /// The parsed-command match of [`Self::dispatch_client`].
  #[allow(clippy::too_many_arguments)]
  async fn execute_parsed_command(
    self: &Arc<Self>,
    command: &DaemonCommand,
    effective_client_id: &Arc<std::sync::Mutex<String>>,
    request_client_id: &str,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    tree_subscriptions: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    connection: &Arc<crate::input_pause_lease::ClientConnectionState>,
    connection_id: &str,
    command_id: String,
    type_name: String,
    stream: &tokio::sync::mpsc::Sender<(Vec<Outbound>, bool)>,
  ) -> (Vec<Value>, bool) {
    let reply = |result| {
      local_reply(&crate::protocol::result_response(
        Some(&command_id),
        &type_name,
        result,
      ))
    };
    match command {
      DaemonCommand::AckResult { .. } => (Vec::new(), false),
      DaemonCommand::RegisterHeadlessParent { .. } => {
        let response = self
          .handle_register_headless_parent(command, connection_id, stream, &command_id, &type_name)
          .await;
        local_reply(&response)
      }
      DaemonCommand::HeadlessParentReceipt { .. } => {
        let response =
          self.handle_headless_parent_receipt(command, connection_id, &command_id, &type_name);
        local_reply(&response)
      }
      DaemonCommand::RelayRanEffect {
        active_session_id, ..
      } if self.headless_parents.target(active_session_id).is_some() => {
        // A child of a headless session: its root's ledger lives
        // in the client process, reached over its connection.
        let response = self
          .relay_ran_effect_to_headless_parent(command, &command_id, &type_name)
          .await;
        local_reply(&response)
      }
      DaemonCommand::Restart { .. } | DaemonCommand::Shutdown { .. } => {
        if let DaemonCommand::Shutdown {
          if_idle: Some(true),
          ..
        } = command
        {
          match self.decide_idle_shutdown().await {
            super::idle_shutdown::IdleShutdown::Commit => {}
            super::idle_shutdown::IdleShutdown::Busy => {
              self.log_line(&format!(
                "{type_name} if idle refused: a session holds work"
              ));
              let response = response_failure(
                Some(&command_id),
                &type_name,
                "The daemon has work in flight; nothing was stopped",
                Some(eukhe_types::daemon::DaemonErrorInfo::DaemonBusy),
              );
              return local_reply(&response);
            }
          }
        }
        let logged_client = request_client_id.replace(['\n', '\r'], " ");
        let logged_command = command_id.replace(['\n', '\r'], " ");
        self.log_line(&format!(
          "{type_name} requested by client {logged_client} (command {logged_command})"
        ));
        let response = response_success(Some(&command_id), &type_name, None);
        let mut lines = vec![response_line(&response)];
        // daemon_closing goes to every client before the exit.
        let closing = daemon_closing_shutdown_event();
        let _ = self.events.send((
          ClientRouting::BroadcastExcept {
            connection_id: connection_id.to_string(),
          },
          std::sync::Arc::new(closing.clone()),
        ));
        lines.push(closing);
        *self.shutdown_owner.lock().unwrap() = Some(connection_id.to_string());
        self.shutting_down.store(true, Ordering::SeqCst);
        self.schedule_shutdown_start(connection_id.to_string());
        self.replacement_gate.open();
        (lines, true)
      }
      DaemonCommand::List {
        all,
        cwd,
        session_dir,
        ..
      } => {
        let rows = self
          .handle_list(*all, cwd.as_deref(), session_dir.as_deref())
          .await;
        local_reply(&super::sessions::list_response(
          &command_id,
          &type_name,
          rows,
        ))
      }
      DaemonCommand::ListSavedSessions {
        cwd,
        session_dir,
        active_session_id,
        scope,
        ..
      } => {
        let rows = self
          .handle_saved_session_list(
            cwd.as_deref(),
            session_dir.as_deref(),
            active_session_id.as_deref(),
            scope,
            &command_id,
            stream,
          )
          .await;
        local_reply(&super::sessions::list_response(
          &command_id,
          &type_name,
          rows,
        ))
      }
      DaemonCommand::RosterSubscribe { .. } => {
        let response = self.handle_roster_subscribe(&command_id, &type_name).await;
        local_reply(&response)
      }
      DaemonCommand::SubscribeStateTree {
        active_session_id, ..
      } => {
        tree_subscriptions.attach(&self.state_tree_subscribers, active_session_id);
        let client_id = effective_client_id.lock().unwrap().clone();
        let (lines, stop) = self
          .route_client_command(
            command,
            &client_id,
            attached,
            &command_id,
            &type_name,
            Some(stream),
          )
          .await;
        let subscribed = lines
          .iter()
          .any(|line| line["type"] == "response" && line["success"] == true);
        if !subscribed {
          tree_subscriptions.detach(&self.state_tree_subscribers, active_session_id);
        }
        (lines, stop)
      }
      DaemonCommand::UnsubscribeStateTree {
        active_session_id, ..
      } => {
        tree_subscriptions.detach(&self.state_tree_subscribers, active_session_id);
        let response = response_success(Some(&command_id), &type_name, None);
        local_reply(&response)
      }
      DaemonCommand::RosterUnsubscribe { .. } => {
        let response = Self::handle_roster_unsubscribe(&command_id, &type_name);
        local_reply(&response)
      }
      DaemonCommand::WorkerIdlePassivation {
        worker_token,
        idle_minutes,
        ..
      } => {
        let response = self
          .handle_worker_idle_passivation(&command_id, &type_name, worker_token, *idle_minutes)
          .await;
        local_reply(&response)
      }
      DaemonCommand::WorkerRosterDelta {
        worker_token,
        summary,
        removed,
        sequence,
        worker_instance_id,
        ..
      } => {
        let response = self
          .handle_worker_roster_delta(
            &command_id,
            &type_name,
            crate::supervisor_roster::WorkerRosterDelta {
              worker_token: worker_token.clone(),
              summary: summary.clone(),
              removed: removed.clone().unwrap_or_default(),
              sequence: *sequence,
              worker_instance_id: worker_instance_id.clone(),
            },
          )
          .await;
        local_reply(&response)
      }
      DaemonCommand::ProviderAdmissionAcquire {
        worker_token,
        provider_id,
        priority,
        ..
      } => {
        let response = self
          .handle_provider_admission_acquire(
            crate::provider_admission::AcquireCommand {
              command_id: &command_id,
              type_name: &type_name,
              worker_token,
              provider_id,
              priority: *priority,
              connection_id,
            },
            stream,
          )
          .await;
        local_reply(&response)
      }
      DaemonCommand::Create { .. } => {
        let client_id = effective_client_id.lock().unwrap().clone();
        (self.handle_create(command, client_id).await).map_or_else(
          |error| {
            let (message, error_info) =
              if let Some(rejection) = error.downcast_ref::<TypedCreateRejection>() {
                (
                  rejection.message.clone(),
                  Some(rejection.error_info.clone()),
                )
              } else {
                (format!("{error:#}"), None)
              };
            (
              vec![response_line(&response_failure(
                Some(&command_id),
                &type_name,
                &message,
                error_info,
              ))],
              false,
            )
          },
          |summary| {
            (
              vec![response_line(&response_success(
                Some(&command_id),
                &type_name,
                Some(summary),
              ))],
              false,
            )
          },
        )
      }
      DaemonCommand::GetDirectWorkerTransport {
        active_session_id, ..
      } => {
        let response = self
          .handle_get_direct_worker_transport(&command_id, &type_name, active_session_id)
          .await;
        local_reply(&response)
      }
      DaemonCommand::GetWorkerLiveness {
        active_session_id, ..
      } => {
        // The process-level verdict: answered here from the
        // worker's pid, never routed to (or queued behind) it.
        let response = self
          .handle_get_worker_liveness(&command_id, &type_name, active_session_id)
          .await;
        local_reply(&response)
      }
      DaemonCommand::SendMessage { .. } => {
        let client_id = effective_client_id.lock().unwrap().clone();
        let response = self
          .handle_send_message(&command_id, &client_id, command)
          .await;
        local_reply(&response)
      }
      DaemonCommand::GetWorkerPeerTransport {
        worker_token,
        target_active_session_id,
        audience,
        ..
      } => {
        let response = self
          .handle_get_worker_peer_transport(
            &command_id,
            &type_name,
            worker_token,
            target_active_session_id,
            *audience,
          )
          .await;
        local_reply(&response)
      }
      DaemonCommand::WorkerRegister { .. } => {
        // Worker self-registration: rebuilds the roster entry from
        // the worker's own identity instead of routing to a session.
        let response = self
          .handle_worker_register(&command_id, &type_name, command)
          .await;
        local_reply(&response)
      }
      DaemonCommand::CancelPromptAdmission {
        active_session_id,
        admission_id,
        cancel_owned,
        ..
      } => {
        self
          .handle_cancel_prompt_admission(
            &connection.prompt_admissions,
            active_session_id,
            admission_id,
            *cancel_owned,
            &command_id,
            &type_name,
          )
          .await
      }
      DaemonCommand::CompleteOwnedSession {
        active_session_id, ..
      } => {
        // Wave b9: the owner stops its session worker (TS
        // supervisor arm).
        let client_id = effective_client_id.lock().unwrap().clone();
        let result = self
          .handle_complete_owned_session(active_session_id, &client_id)
          .await;
        reply(result)
      }
      DaemonCommand::PromoteOwnedSession {
        active_session_id, ..
      } => {
        // Wave b9: the owner clears the ownership (TS
        // `promoteOwnedWorker`).
        let client_id = effective_client_id.lock().unwrap().clone();
        let result = self
          .handle_promote_owned_session(active_session_id, &client_id)
          .await;
        reply(result)
      }
      DaemonCommand::RetryWorker {
        active_session_id, ..
      } => {
        // Wave b9 (the audit's retry_worker fix): the recovery is
        // a supervisor arm - the worker never sees the command.
        let client_id = effective_client_id.lock().unwrap().clone();
        let result = self
          .handle_retry_worker(active_session_id, &client_id)
          .await;
        reply(result)
      }
      DaemonCommand::AbortCompaction { .. } => {
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_abort_compaction(command, &client_id, attached, &command_id, &type_name)
          .await
      }
      DaemonCommand::AcquireSessionInputPause { .. } => {
        // The supervisor-owned lease path (wave b8, TS supervisor
        // arm): resolve, rewrite the lease key, forward, record.
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_acquire_session_input_pause(
            connection,
            command,
            &client_id,
            &command_id,
            &type_name,
          )
          .await
      }
      DaemonCommand::ReleaseSessionInputPause { .. } => {
        // The supervisor-owned release (wave b8): the TS outcome
        // ladder over the lease table.
        self
          .handle_release_session_input_pause(connection, command, &command_id, &type_name)
          .await
      }
      DaemonCommand::Detach {
        active_session_id, ..
      } => {
        let client_id = effective_client_id.lock().unwrap().clone();
        let attached_ids = attached.session_ids();
        let marked = Self::begin_detach_pause_bookkeeping(
          connection,
          active_session_id.as_deref(),
          &attached_ids,
        );
        let outcome = self
          .route_client_command(
            command,
            &client_id,
            attached,
            &command_id,
            &type_name,
            Some(stream),
          )
          .await;
        if outcome.0.first().is_some_and(|line| {
          line.get("success").and_then(Value::as_bool) == Some(false)
            && line
              .get("error")
              .and_then(Value::as_str)
              .is_some_and(|error| error.starts_with("Unknown active session:"))
        }) {
          return (
            vec![response_line(&response_success(
              Some(&command_id),
              &type_name,
              None,
            ))],
            false,
          );
        }
        let succeeded = outcome
          .0
          .first()
          .is_some_and(|line| line.get("success").and_then(Value::as_bool) == Some(true));
        if succeeded {
          self
            .release_client_pauses_for_sessions(connection, &marked)
            .await;
        }
        outcome
      }
      DaemonCommand::Reattach {
        active_session_id,
        target_active_session_id,
        ..
      } => {
        let client_id = effective_client_id.lock().unwrap().clone();
        let outcome = self
          .route_client_command(
            command,
            &client_id,
            attached,
            &command_id,
            &type_name,
            Some(stream),
          )
          .await;
        let mut cleared = vec![active_session_id.clone(), target_active_session_id.clone()];
        if let Ok(resident) = self.registry.resolve(target_active_session_id).await {
          cleared.push(resident.worker_id.clone());
        }
        Self::clear_detaching_after_reattach(connection, &cleared);
        outcome
      }
      DaemonCommand::AgentMessagesStatus {
        active_session_id, ..
      } if active_session_id.is_none() => {
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_agent_messages_status_broadcast(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::ListAgentPeers {
        worker_token,
        scope,
        ..
      } => {
        // `list_agent_peers` (wave b11, TS supervisor arm): the
        // worker-token-authenticated peer roster.
        self
          .handle_list_agent_peers(worker_token, *scope, &command_id, &type_name)
          .await
      }
      DaemonCommand::RenameSavedSession { .. } => {
        // `rename_saved_session` (wave b11): the reservation ladder
        // plus the offline catalog rename or the worker forward.
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_rename_saved_session(command, &client_id, attached, &command_id, &type_name)
          .await
      }
      DaemonCommand::DeleteSavedSession {
        active_session_id, ..
      } if active_session_id.is_none() => {
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_delete_saved_session(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::CronList {
        active_session_id, ..
      } if active_session_id.is_none() => {
        // Selector-less `cron_list` (wave b10, TS supervisor arm):
        // merge the live workers' jobs with the passive ones.
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_cron_list_catalog(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::HeartbeatsList {
        active_session_id, ..
      } if active_session_id.is_none() => {
        // Selector-less `heartbeats_list` (wave b10): the merged
        // heartbeat catalog.
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_heartbeats_list_catalog(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::CronCancel {
        active_session_id, ..
      } if active_session_id.is_none() => {
        // Selector-less `cron_cancel` (wave b10): the owner-worker
        // search, then the passive store, then the TS error.
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_cron_cancel_catalog(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::HeartbeatManage { .. } => {
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_heartbeat_manage_catalog(command, &client_id, attached, &command_id, &type_name)
          .await
      }
      DaemonCommand::CronAdd { .. } => {
        // `cron_add` (wave b10): the routed add plus the
        // ownership promotion the command may ask for.
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_cron_add_catalog(command, &client_id, attached, &command_id, &type_name)
          .await
      }
      DaemonCommand::HeartbeatSet { .. } => {
        // `heartbeat_set` (wave b10): the same
        // forward-and-promote path as `cron_add`.
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_heartbeat_set_catalog(command, &client_id, attached, &command_id, &type_name)
          .await
      }
      DaemonCommand::AgentMessagesPause {
        active_session_id, ..
      }
      | DaemonCommand::AgentMessagesResume {
        active_session_id, ..
      } if active_session_id.is_none() => {
        // Selector-less pause/resume (TS supervisor arm): the
        // broadcast to every live worker.
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .handle_agent_messages_pause_resume_broadcast(
            command,
            &client_id,
            &command_id,
            &type_name,
          )
          .await
      }
      command => {
        let client_id = effective_client_id.lock().unwrap().clone();
        self
          .route_client_command(
            command,
            &client_id,
            attached,
            &command_id,
            &type_name,
            Some(stream),
          )
          .await
      }
    }
  }
}

#[cfg(test)]
#[path = "clients_tests.rs"]
mod tests;

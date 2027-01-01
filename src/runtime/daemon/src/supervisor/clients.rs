use std::sync::PoisonError;

use eukhe_types::daemon::DaemonServerCapability;

use super::{
  broadcast, current_protocol_info, daemon_closing_shutdown_event, json, local_reply,
  parse_supervisor_command_line, response_failure, response_line, response_success, subscribers,
  util, Arc, AsyncBufReadExt, AsyncWriteExt, BufReader, ClientRouting, DaemonCommand,
  DaemonOutbound, DaemonRuntimeIdentity, EnvelopeParseError, Map, Ordering, Outbound,
  ResidentWorker, Result, RouteAdmission, Supervisor, TransportStream, TypedCreateRejection, Value,
  DAEMON_APP_VERSION, DAEMON_SCHEMA_ID, DAEMON_SCHEMA_REVISION, ROUTE_TIMEOUT_MS,
};
use crate::prompt_admission::{AdmissionRegisterError, PromptRoute};

struct ClientConnection<'a> {
  supervisor: &'a Arc<Supervisor>,
  id: &'a str,
}

impl Drop for ClientConnection<'_> {
  fn drop(&mut self) {
    self.supervisor.close_client_connection(self.id);
    self.supervisor.provider_admission.close_connection(self.id);
  }
}

struct ClientRequest {
  command_id: String,
  command: DaemonCommand,
  client_id: String,
  admission: Result<Option<PromptRoute>, AdmissionRegisterError>,
}

impl ClientRequest {
  fn bind(
    supervisor: &Arc<Supervisor>,
    connection_id: &str,
    connection: &crate::input_pause_lease::ClientConnectionState,
    envelope: crate::protocol::DaemonCommandEnvelope,
  ) -> Result<Self, EnvelopeParseError> {
    let client_id = supervisor
      .bind_client(connection_id, envelope.client_id)
      .ok_or_else(|| EnvelopeParseError::Invalid("client connection closed".to_owned()))?;
    Ok(Self {
      // Reserve in wire order, before a duplicate or cancellation can dispatch.
      admission: connection
        .prompt_admissions
        .register_prompt(&envelope.command),
      command_id: envelope.id,
      command: envelope.command,
      client_id,
    })
  }
}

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
  if let DaemonCommand::Attach { capabilities, .. } | DaemonCommand::Reattach { capabilities, .. } =
    command
  {
    payload["capabilities"] = json!(["attach_snapshot", "event_sequence", "slim_attach"]);
    payload["clientCapabilities"] = json!(crate::snapshot_stream::attach_client_capabilities(
      capabilities.as_deref()
    ));
  }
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
  payload["clientId"] = json!(client_id);
  Ok((type_name, payload))
}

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
  fn client_capabilities(&self) -> Vec<DaemonServerCapability> {
    crate::observation::factory_activity::advertised_server_capabilities(&self.options.agent_dir)
  }

  async fn write_dispatch<W: AsyncWriteExt + Unpin>(
    &self,
    writer: &mut W,
    lines: Vec<Outbound>,
    subscribed: &mut bool,
  ) -> Result<()> {
    if lines.is_empty() {
      return Ok(());
    }
    let mut buffer = Vec::new();
    for outbound in lines {
      match outbound {
        Outbound::Line(mut value) => {
          self.prepare_roster_response(&mut value, subscribed);
          serde_json::to_writer(&mut buffer, &value)?;
          buffer.push(b'\n');
        }
        Outbound::Raw(line) if buffer.is_empty() => buffer = line,
        Outbound::Raw(line) => buffer.extend_from_slice(&line),
      }
    }
    write_raw_line(writer, &buffer).await
  }

  fn prepare_roster_response(&self, value: &mut Value, subscribed: &mut bool) {
    if value.get("type").and_then(Value::as_str) != Some("response")
      || value.get("success").and_then(Value::as_bool) != Some(true)
    {
      return;
    }
    match value.get("command").and_then(Value::as_str) {
      Some("roster_subscribe") => {
        let roster = self
          .roster
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .entries();
        value["data"] = json!({ "roster": roster });
        *subscribed = true;
      }
      Some("roster_unsubscribe") => *subscribed = false,
      _ => {}
    }
  }

  fn current_roster_push<'a>(&self, payload: &'a Value) -> Option<std::borrow::Cow<'a, Value>> {
    let mut payload = std::borrow::Cow::Borrowed(payload);
    let roster = self.roster.lock().unwrap_or_else(PoisonError::into_inner);
    let mut published = self
      .last_published_roster
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    retain_roster_rows(&mut payload, "changed", |entry| {
      let Some(id) = entry.get("agentId").and_then(Value::as_str) else {
        return false;
      };
      let Some(revision) = roster.row_revision(id) else {
        return false;
      };
      let cached = published.get_mut(id);
      if let Some(row) = &cached {
        if row.revision == Some(revision) {
          return row.value == *entry;
        }
      }
      let Some(current) = roster
        .get(id)
        .and_then(|row| serde_json::to_value(row).ok())
      else {
        return false;
      };
      if let Some(row) = cached {
        if row.value == current {
          row.revision = Some(revision);
        }
      }
      current == *entry
    });
    drop(published);
    retain_roster_rows(&mut payload, "removed", |id| {
      id.as_str().is_some_and(|id| roster.get(id).is_none())
    });
    drop(roster);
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

  async fn ensure_shutdown_if_owner(self: &Arc<Self>, connection_id: &str) {
    let is_shutdown_owner = self
      .shutdown_owner
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_deref()
      == Some(connection_id);
    if is_shutdown_owner {
      self.ensure_shutdown_started().await;
    }
  }

  pub(crate) async fn handle_client(
    self: Arc<Self>,
    stream: Box<dyn TransportStream>,
  ) -> Result<()> {
    let connection_id = util::new_display_id();
    self.open_client_connection(&connection_id);
    let client = ClientConnection {
      supervisor: &self,
      id: &connection_id,
    };
    let served = Arc::clone(&self).serve_client(stream, client).await;
    self.headless_connection_closed(&connection_id).await;
    served
  }

  async fn serve_client(
    self: Arc<Self>,
    stream: Box<dyn TransportStream>,
    client: ClientConnection<'_>,
  ) -> Result<()> {
    let connection_id = client.id.to_owned();
    let (reader, mut writer) = stream.split();
    let supervisor = Arc::clone(&self);
    let factory_capabilities =
      tokio::task::spawn_blocking(move || supervisor.client_capabilities())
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

    let mut reader = BufReader::new(reader).lines();
    let mut events = self.events.subscribe();
    let (targeted_tx, mut targeted_rx) = tokio::sync::mpsc::channel::<subscribers::EventLine>(
      crate::transport::backpressure::TARGETED_EVENT_QUEUE_CAPACITY,
    );
    let tree_subscriptions =
      subscribers::ClientSubscriptions::new(connection_id.clone(), targeted_tx.clone());
    let attached = subscribers::ClientSubscriptions::new(connection_id.clone(), targeted_tx);
    let mut roster_subscribed = false;
    let connection = Arc::new(crate::input_pause_lease::ClientConnectionState::new());
    let (dispatch_tx, mut dispatch_rx) = tokio::sync::mpsc::channel::<(Vec<Outbound>, bool)>(
      crate::transport::backpressure::CLIENT_OUTBOUND_CAPACITY,
    );
    let dispatch_slots = Arc::new(tokio::sync::Semaphore::new(
      crate::transport::backpressure::CLIENT_DISPATCH_CONCURRENCY,
    ));
    let served = loop {
      tokio::select! {
          biased;
          read = async {
              let dispatch_slot = Arc::clone(&dispatch_slots).acquire_owned().await;
              (reader.next_line().await, dispatch_slot)
          } => {
              let (Ok(Some(line)), Ok(dispatch_slot)) = read else { break Ok(()) };
              let trimmed = line.trim();
              if trimmed.is_empty() {
                  continue;
              }
              let supervisor = Arc::clone(&self);
              let parsed = parse_supervisor_command_line(trimmed)
                  .and_then(|envelope| ClientRequest::bind(&self, &connection_id, &connection, envelope));
              let attached = Arc::clone(&attached);
              let tree_subscriptions = Arc::clone(&tree_subscriptions);
              let connection = Arc::clone(&connection);
              let dispatch_tx = dispatch_tx.clone();
              let stream_tx = dispatch_tx.clone();
              let connection_id = connection_id.clone();
              tokio::spawn(async move {
                  let (lines, stop) = supervisor
                      .dispatch_client(
                          &line,
                          parsed,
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
                      break Err(error);
                  }
              } else {
                  break Ok(());
              }
          }
          dispatched = dispatch_rx.recv() => {
              let Some((lines, stop)) = dispatched else { break Ok(()) };
              if let Err(error) = self.write_dispatch(&mut writer, lines, &mut roster_subscribed).await {
                  if stop {
                      self.ensure_shutdown_started().await;
                  }
                  break Err(error);
              }
              if stop {
                  self.ensure_shutdown_started().await;
                  break Ok(());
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
                              break Err(error);
                          }
                      }
                  }
                  Err(broadcast::error::RecvError::Lagged(skipped)) => {
                      self.log_line(&format!(
                          "client {connection_id} lagged on the event ring: {skipped} events dropped"
                      ));
                  }
                  Err(broadcast::error::RecvError::Closed) => break Ok(()),
              }
          }
      }
    };
    drop(client);
    connection.prompt_admissions.cancel_all_waiting();
    drop(targeted_rx);
    self.ensure_shutdown_if_owner(&connection_id).await;
    let attachments =
      attached.take_attachments(&self.session_subscribers, &self.editor_subscribers);
    tree_subscriptions.detach_all(&self.state_tree_subscribers);
    for (active_session_id, clients) in attachments {
      if let Ok(resident) = self.resolve_session(&active_session_id).await {
        for client_id in clients {
          self.detach_client_from_worker(&resident, &client_id).await;
        }
      }
    }
    self.release_all_client_pauses(&connection).await;
    served
  }

  pub(super) async fn detach_client_from_worker(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    client_id: &str,
  ) {
    let _ = self
      .route_command_typed(
        resident,
        "detach",
        json!({ "type": "detach", "clientId": client_id }),
        ROUTE_TIMEOUT_MS,
        RouteAdmission::SupervisorInternal,
      )
      .await;
  }

  #[allow(clippy::too_many_arguments)]
  async fn dispatch_client(
    self: &Arc<Self>,
    line: &str,
    parsed: Result<ClientRequest, EnvelopeParseError>,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    tree_subscriptions: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    connection: &Arc<crate::input_pause_lease::ClientConnectionState>,
    connection_id: &str,
    stream: &tokio::sync::mpsc::Sender<(Vec<Outbound>, bool)>,
  ) -> (Vec<Outbound>, bool) {
    let ClientRequest {
      command_id,
      command,
      client_id: request_client_id,
      admission,
    } = match parsed {
      Ok(request) => request,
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
    let admission = match admission {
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
    let type_name = command.wire_name().to_string();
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
      self
        .route_prompt_with_admission(
          route,
          &command,
          &request_client_id,
          attached,
          command_id,
          type_name,
        )
        .await
    } else {
      self
        .execute_parsed_command(
          &command,
          request_client_id,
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
  #[allow(clippy::too_many_arguments)]
  async fn execute_parsed_command(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: String,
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
        let logged_client = client_id.replace(['\n', '\r'], " ");
        let logged_command = command_id.replace(['\n', '\r'], " ");
        self.log_line(&format!(
          "{type_name} requested by client {logged_client} (command {logged_command})"
        ));
        let response = response_success(Some(&command_id), &type_name, None);
        let mut lines = vec![response_line(&response)];
        let closing = daemon_closing_shutdown_event();
        let _ = self.events.send((
          ClientRouting::BroadcastExcept {
            connection_id: connection_id.to_string(),
          },
          std::sync::Arc::new(closing.clone()),
        ));
        lines.push(closing);
        *self
          .shutdown_owner
          .lock()
          .unwrap_or_else(PoisonError::into_inner) = Some(connection_id.to_string());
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
        rest,
        ..
      } => {
        let rows = if active_session_id.is_none()
          && rest.get("rootsOnly").and_then(Value::as_bool) == Some(true)
        {
          let current = scope.as_str() == Some("current");
          self
            .handle_saved_roots(
              session_dir.as_deref(),
              cwd.as_deref().filter(|_| current),
              rest.get("rootId").and_then(Value::as_str),
            )
            .await
        } else {
          self
            .handle_saved_session_list(
              cwd.as_deref(),
              session_dir.as_deref(),
              active_session_id.as_deref(),
              scope,
              &command_id,
              stream,
            )
            .await
        };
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
            crate::observation::supervisor_roster::WorkerRosterDelta {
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
            crate::models::provider_admission::AcquireCommand {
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
      DaemonCommand::ProviderAdmissionFinish {
        acquire_id,
        outcome,
        retry_after_ms,
        ..
      } => local_reply(&self.handle_provider_admission_finish(
        &command_id,
        connection_id,
        acquire_id,
        outcome,
        *retry_after_ms,
      )),
      DaemonCommand::Create { .. } => (self.handle_create(command, client_id).await).map_or_else(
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
      ),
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
        let response = self
          .handle_get_worker_liveness(&command_id, &type_name, active_session_id)
          .await;
        local_reply(&response)
      }
      DaemonCommand::SendMessage { .. } => {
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
        let result = self
          .handle_complete_owned_session(active_session_id, &client_id)
          .await;
        reply(result)
      }
      DaemonCommand::PromoteOwnedSession {
        active_session_id, ..
      } => {
        let result = self
          .handle_promote_owned_session(active_session_id, &client_id)
          .await;
        reply(result)
      }
      DaemonCommand::RetryWorker {
        active_session_id, ..
      } => {
        let result = self
          .handle_retry_worker(active_session_id, &client_id)
          .await;
        reply(result)
      }
      DaemonCommand::AbortCompaction { .. } => {
        self
          .handle_abort_compaction(command, &client_id, attached, &command_id, &type_name)
          .await
      }
      DaemonCommand::AcquireSessionInputPause { .. } => {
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
        self
          .handle_release_session_input_pause(connection, command, &command_id, &type_name)
          .await
      }
      DaemonCommand::Detach {
        active_session_id, ..
      } => {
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
        if let Ok(resident) = self.resolve_session(target_active_session_id).await {
          cleared.push(resident.worker_id.clone());
        }
        Self::clear_detaching_after_reattach(connection, &cleared);
        outcome
      }
      DaemonCommand::AgentMessagesStatus {
        active_session_id, ..
      } if active_session_id.is_none() => {
        self
          .handle_agent_messages_status_broadcast(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::ListAgentPeers {
        worker_token,
        scope,
        ..
      } => {
        self
          .handle_list_agent_peers(worker_token, *scope, &command_id, &type_name)
          .await
      }
      DaemonCommand::RenameSavedSession { .. } => {
        self
          .handle_rename_saved_session(command, &client_id, attached, &command_id, &type_name)
          .await
      }
      DaemonCommand::DeleteSavedSession {
        active_session_id, ..
      } if active_session_id.is_none() => {
        self
          .handle_delete_saved_session(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::CronList {
        active_session_id, ..
      } if active_session_id.is_none() => {
        self
          .handle_cron_list_catalog(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::HeartbeatsList {
        active_session_id, ..
      } if active_session_id.is_none() => {
        self
          .handle_heartbeats_list_catalog(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::CronCancel {
        active_session_id, ..
      } if active_session_id.is_none() => {
        self
          .handle_cron_cancel_catalog(command, &client_id, &command_id, &type_name)
          .await
      }
      DaemonCommand::HeartbeatManage { .. } => {
        self
          .handle_heartbeat_manage_catalog(command, &client_id, attached, &command_id, &type_name)
          .await
      }
      DaemonCommand::CronAdd { .. } => {
        self
          .handle_cron_add_catalog(command, &client_id, attached, &command_id, &type_name)
          .await
      }
      DaemonCommand::HeartbeatSet { .. } => {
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

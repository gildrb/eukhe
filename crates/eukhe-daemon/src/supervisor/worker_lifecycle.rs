use super::interrupted_runs::InterruptedRun;
use super::launch_budget::{
  DEFAULT_WORKER_CONNECT_TIMEOUT_MS, WORKER_CONNECT_BACKOFF_MS, WORKER_CONNECT_PROBE_MS,
  WORKER_CONNECT_TIMEOUT_ENV,
};
use super::routing::WORKER_REQUEST_TIMEOUT_MS;
use super::{
  anyhow, create_command_payload, json, socket, util, Arc, Context, DaemonCommand,
  DaemonWorkerDescriptor, DaemonWorkerLifecycle, DurableDaemonCreateCommand, Duration, Map,
  Ordering, Path, ResidentWorker, Result, RouteAdmission, Supervisor, TempSync,
  TypedCreateRejection, Value,
};
use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::timeouts;
use eukhe_types::daemon::StopOutcome;

fn requested_thinking(value: Option<&Value>) -> Result<Option<&'static str>> {
  let Some(value) = value else {
    return Ok(None);
  };
  let level = value
    .as_str()
    .ok_or_else(|| anyhow!("Invalid thinking level: expected a string"))?;
  let thinking = eukhe_types::ai::ModelThinkingLevel::parse(level).ok_or_else(|| {
        anyhow!(
            "Invalid thinking level \"{level}\". Valid values: off, minimal, low, medium, high, xhigh, max"
        )
    })?;
  Ok(Some(thinking.wire_name()))
}

impl Supervisor {
  pub(super) async fn finish_tombstoned_stop(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    alive: bool,
  ) {
    let kill_stop = resident.descriptor.lock().await.archive_on_stop == Some(true);
    if alive {
      resident.intentional_stop.store(true, Ordering::SeqCst);
      let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
      if matches!(
        self.connect_worker_for_stop(resident, deadline).await,
        Ok(())
      ) {
        let command = if kill_stop { "kill" } else { "shutdown" };
        let remaining_ms = deadline
          .saturating_duration_since(tokio::time::Instant::now())
          .as_millis() as u64;
        if remaining_ms > 0 {
          let _ = self
            .route_command_typed(
              resident,
              command,
              json!({}),
              remaining_ms,
              RouteAdmission::Control,
            )
            .await;
        }
      }
    }
    if kill_stop {
      let settled = self.finalize_worker_stop(resident, None).await;
      if settled {
        self.retire_worker_after_stop(resident).await;
        self.log_line(&format!(
          "finished the tombstoned stop of session worker {}",
          resident.worker_id
        ));
      } else {
        self.log_line(&format!(
          "tombstoned stop of session worker {} not settled; descriptor kept",
          resident.worker_id
        ));
      }
    } else {
      self.finalize_stop_if_owned(resident).await;
      self.retire_worker_after_stop(resident).await;
      self.log_line(&format!(
        "finished the tombstoned per-session stop of session worker {}",
        resident.worker_id
      ));
    }
  }

  pub(crate) async fn launch_worker(
    self: &Arc<Self>,
    create: &DaemonCommand,
    owner_client_id: Option<String>,
  ) -> Result<(Arc<ResidentWorker>, Value)> {
    let DaemonCommand::Create {
      session_path,
      continue_recent,
      no_session,
      name,
      config,
      runtime_metadata,
      env,
      ..
    } = create
    else {
      return Err(anyhow!("launch_worker requires a create command"));
    };
    let client_env = env
      .as_ref()
      .map(crate::herdr::filter_client_env)
      .filter(|env| !env.is_empty());
    Supervisor::wait_for_adoption_signal(&mut self.boot_adoption.subscribe()).await;
    let _launch = self.replacement_gate.enter_launch().await;
    if self.shutting_down.load(Ordering::SeqCst) {
      return Err(anyhow!("Supervisor is shutting down"));
    }
    let config_value = |key: &str| config.as_ref().and_then(|config| config.get(key));
    let config_string = |key: &str| config_value(key).and_then(Value::as_str);
    let named_cwd = config_string("cwd")
      .filter(|cwd| !cwd.is_empty())
      .map(str::to_string)
      .or_else(|| {
        session_path.as_deref().and_then(|path| {
          crate::session_store::read_session_info(std::path::Path::new(path)).map(|info| info.cwd)
        })
      });
    let cwd_value = crate::session_cwd::session_cwd(named_cwd.as_deref())?
      .to_string_lossy()
      .into_owned();
    let session_dir = config_string("sessionDir");
    let thinking = requested_thinking(config_value("thinking"))?;
    if *no_session == Some(true) && session_path.is_some() {
      return Err(anyhow!(
        "Session cannot be both no-session and session-pathed"
      ));
    }
    if *continue_recent == Some(true) {
      return Err(anyhow!(
                "continueRecent is not supported: pass sessionPath to reopen a session, or open one through the agents view"
            ));
    }
    let worker_id = util::new_display_id();
    let worker_socket = socket::worker_socket_path(&self.options.socket_path, &worker_id);
    let now = util::now_iso();
    let mut durable_rest = serde_json::Map::new();
    durable_rest.insert("cwd".to_string(), Value::String(cwd_value));
    for (key, value) in [
      ("sessionDir", session_dir),
      ("name", name.as_deref()),
      ("script", config_string("script")),
      ("provider", config_string("provider")),
      ("model", config_string("model")),
      ("apiKey", config_string("apiKey")),
      ("thinking", thinking),
    ] {
      if let Some(value) = value {
        durable_rest.insert(key.to_string(), Value::String(value.to_string()));
      }
    }
    for key in [
      "rlmDepth",
      "rlmMaxDepth",
      "parentSessionPath",
      "sessionId",
      "models",
      "childScript",
      "spawnedByRequestId",
      "systemPrompt",
      "appendSystemPrompt",
      "skills",
      "promptTemplates",
      "autonomous",
      "acceptance",
      "cvarFamily",
      "budget",
    ] {
      if let Some(value) = config_value(key) {
        durable_rest.insert(key.to_string(), value.clone());
      }
    }
    if let Some(client_env) = client_env {
      durable_rest.insert("env".to_string(), serde_json::to_value(client_env)?);
    }
    if let Some(metadata) = runtime_metadata {
      if let Some(child_id) = metadata.get("rlmChildId") {
        durable_rest.insert("rlmChildId".to_string(), child_id.clone());
      }
      durable_rest.insert("runtimeMetadata".to_string(), metadata.clone());
    }
    let recovery_journal_path = self.descriptor_dir.join(format!(
      "{worker_id}{}",
      crate::journal::RECOVERY_JOURNAL_SUFFIX
    ));
    let descriptor = DaemonWorkerDescriptor {
      version: 2,
      worker_id: worker_id.clone(),
      pid: 0,
      process_start_id: None,
      socket_path: worker_socket.to_string_lossy().to_string(),
      recovery_journal_path: recovery_journal_path.to_string_lossy().to_string(),
      orphan_process_journal_path: None,
      supervisor_socket_path: self.options.socket_path.to_string_lossy().to_string(),
      authentication_token: uuid::Uuid::new_v4().to_string(),
      worker_instance_id: Some(uuid::Uuid::new_v4().to_string()),
      root_active_session_id: worker_id.clone(),
      owner_client_id,
      root_session_id: None,
      session_file: session_path.clone(),
      session_dir: session_dir.map(str::to_string),
      created_at: now.clone(),
      updated_at: now,
      lifecycle: DaemonWorkerLifecycle::Starting,
      create_command: DurableDaemonCreateCommand {
        session_path: session_path.clone(),
        no_session: *no_session,
        rest: durable_rest,
      },
      consecutive_failures: 0,
      stop_requested_at: None,
      archive_on_stop: None,
      last_failure_at: None,
      last_error: None,
      rest: Map::default(),
    };
    let descriptor_path = self.descriptor_dir.join(format!("{worker_id}.json"));
    let resident = ResidentWorker::new(worker_id.clone(), descriptor, descriptor_path);
    self.registry.insert(Arc::clone(&resident)).await;
    self.schedule_owned_worker_cleanup(&resident).await;
    let child = match self
      .spawn_connected_worker(&resident, TempSync::Unsynced)
      .await
    {
      Ok(child) => child,
      Err(error) => {
        self.rollback_launch(&resident).await;
        return Err(error);
      }
    };
    let (create_payload, interrupted_run) = {
      let descriptor = resident.descriptor.lock().await;
      let mut payload = create_command_payload(&descriptor.create_command);
      let interrupted_run = descriptor.session_file.clone().and_then(|session_file| {
        self.interrupted_runs.launched(&session_file);
        let run = self.interrupted_runs.payload_for(&session_file)?;
        payload["interruptedRun"] = run.clone();
        Some((session_file, run))
      });
      (payload, interrupted_run)
    };
    let (mut child, response) = match self
      .send_worker_create(&resident, child, create_payload)
      .await
    {
      Ok(created) => created,
      Err(error) => {
        self.rollback_launch(&resident).await;
        return Err(error);
      }
    };
    if !response.success {
      self.discard_launched_worker(&resident, &mut child).await;
      return Err(match response.error_info {
        Some(error_info) => {
          let message = response.error.unwrap_or_default();
          let headline = message.lines().next().unwrap_or_default();
          match &error_info {
            eukhe_types::daemon::DaemonErrorInfo::SessionAlreadyActive {
              session_path,
              active_session_id,
            } => self.log_line(&format!(
              "create refused: session file {session_path} is already active{} -- {headline}",
              active_session_id
                .as_deref()
                .map_or_default(|id| format!(" in {id}")),
            )),
            _ => self.log_line(&format!("create refused -- {headline}")),
          }
          TypedCreateRejection {
            message,
            error_info,
          }
          .into()
        }
        None => anyhow!(
          "session worker create failed: {}",
          response.error.unwrap_or_default()
        ),
      });
    }
    if let Some((session_file, run)) = &interrupted_run {
      self
        .interrupted_runs
        .settle(session_file, &worker_id, run, response.data.as_ref());
    }
    let create_summary = response
      .data
      .unwrap_or_else(|| json!({ "id": resident.worker_id }));
    let session_file = create_summary
      .get("sessionFile")
      .and_then(Value::as_str)
      .filter(|file| !file.is_empty());
    if *no_session != Some(true) && session_file.is_none() {
      self.rollback_created_worker(&resident, &mut child).await;
      return Err(anyhow!("session worker create returned no session file"));
    }
    let persisted_binding =
      Self::update_worker_descriptor(&resident, TempSync::Synced, |descriptor| {
        descriptor.lifecycle = DaemonWorkerLifecycle::Ready;
        descriptor.root_session_id = create_summary
          .get("sessionId")
          .and_then(Value::as_str)
          .map(str::to_string);
        if let Some(session_file) = session_file {
          descriptor.session_file = Some(session_file.to_string());
          descriptor.create_command.session_path = Some(session_file.to_string());
        }
        (
          descriptor.root_session_id.clone(),
          descriptor.session_file.clone(),
        )
      })
      .await;
    let (root_session_id, session_file) = match persisted_binding {
      Ok(binding) => binding,
      Err(error) => {
        self.rollback_created_worker(&resident, &mut child).await;
        return Err(error);
      }
    };
    self.record_session_binding(
      &worker_id,
      root_session_id.as_deref(),
      session_file.as_deref(),
    );
    resident.note_session_ready();
    self.spawn_monitor(Arc::clone(&resident), Some(child), /*adopted_pid*/ 0);
    Ok((resident, create_summary))
  }

  async fn rollback_launch(&self, resident: &Arc<ResidentWorker>) {
    self.registry.remove(&resident.worker_id).await;
    let _ = std::fs::remove_file(&resident.descriptor_path);
  }

  async fn rollback_created_worker(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    child: &mut super::Child,
  ) {
    let _ = self.stop_worker(resident).await;
    self.discard_launched_worker(resident, child).await;
  }

  async fn discard_launched_worker(
    &self,
    resident: &Arc<ResidentWorker>,
    child: &mut super::Child,
  ) {
    let _ = child.kill().await;
    let _ = std::fs::remove_file(&resident.descriptor_path);
    self.registry.remove(&resident.worker_id).await;
  }

  pub(super) async fn send_worker_create(
    &self,
    resident: &Arc<ResidentWorker>,
    mut child: super::Child,
    payload: Value,
  ) -> Result<(super::Child, DaemonResponse)> {
    match self
      .route_command_typed(
        resident,
        "create",
        payload,
        WORKER_REQUEST_TIMEOUT_MS,
        RouteAdmission::SupervisorInternal,
      )
      .await
    {
      Ok(response) => Ok((child, response)),
      Err(error) => {
        let _ = child.kill().await;
        Err(error)
      }
    }
  }

  pub(super) async fn tombstone_rlm_child(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    child_id: Option<&str>,
    reason: crate::rlm_ledger::RlmLedgerDeleteReason,
  ) -> Result<()> {
    let (session_file, session_dir, child_id) = {
      let descriptor = resident.descriptor.lock().await;
      let session_file = descriptor
        .session_file
        .clone()
        .ok_or_else(|| anyhow!("deleted RLM subagent has no session file"))?;
      let session_dir = descriptor
        .create_command
        .rest
        .get("sessionDir")
        .and_then(Value::as_str)
        .map_or_else(
          || {
            Path::new(&session_file)
              .parent()
              .map_or_default(|dir| dir.to_string_lossy().to_string())
          },
          str::to_string,
        );
      (
        session_file,
        session_dir,
        child_id.map(str::to_string).or_else(|| {
          descriptor
            .create_command
            .rest
            .get("rlmChildId")
            .and_then(Value::as_str)
            .map(str::to_string)
        }),
      )
    };
    let Some(child_id) = child_id else {
      anyhow::bail!("deleted RLM subagent is missing its child id");
    };
    let ledger = self
      .rlm_spawn_ledger_for(None)
      .await
      .with_context(|| "resolve the spawn ledger sessions dir".to_string())?;
    ledger
      .append_delete(&child_id, &session_file, reason)
      .with_context(|| format!("tombstone RLM subagent {child_id}"))?;
    let display = crate::rlm_ledger::read_rlm_subagent_display(Path::new(&session_dir));
    let tombstone = match display {
      Some(mut display) => {
        display.status = crate::rlm_ledger::DisplayStatus::Deleted;
        display.child_id = child_id;
        display.session_dir = session_dir;
        display
      }
      None => crate::rlm_ledger::RlmSubagentDisplayEntry {
        type_tag: crate::rlm_ledger::DisplayTag::RlmSubagent,
        child_id,
        session_name: String::new(),
        session_dir,
        session_file,
        rlm_parent_node_id: None,
        prompt: None,
        spawn_code: None,
        model: None,
        status: crate::rlm_ledger::DisplayStatus::Deleted,
        created_at: 0,
      },
    };
    if let Err(error) = crate::rlm_ledger::write_rlm_subagent_display(&tombstone) {
      self.log_line(&format!(
        "failed to reconcile display entry for tombstoned RLM subagent {}: {error:#}",
        tombstone.child_id
      ));
    }
    Ok(())
  }

  pub(super) async fn finish_plain_kill_stop(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    rest: &Map<String, Value>,
  ) -> Result<StopOutcome> {
    let outcome = self.stop_worker(resident).await.inspect_err(|error| {
            self.log_line(&format!(
                "session worker {} stop after kill failed: {error:#}; the stop never durably started and stays retryable",
                resident.worker_id
            ));
        })?;
    let deleted_child = rest
      .get("rlmLedgerDelete")
      .and_then(Value::as_str)
      .and_then(crate::rlm_ledger::RlmLedgerDeleteReason::from_wire)
      .map(|_| crate::stop_cleanup::DeletedChild {
        child_id: rest
          .get("rlmChildId")
          .and_then(Value::as_str)
          .unwrap_or_default()
          .to_string(),
      });
    self
      .finalize_worker_stop(resident, deleted_child.as_ref())
      .await;
    Ok(outcome)
  }

  pub(crate) async fn handle_worker_idle_passivation(
    self: &Arc<Self>,
    command_id: &str,
    type_name: &str,
    worker_token: &str,
    idle_minutes: Option<u64>,
  ) -> DaemonResponse {
    let Some(resident) = self.registry.find_by_token(worker_token).await else {
      return response_failure(
        Some(command_id),
        type_name,
        "Worker authentication failed",
        None,
      );
    };
    if resident.descriptor.lock().await.owner_client_id.is_some() {
      return response_failure(
        Some(command_id),
        type_name,
        "Idle passivation is refused for a client-owned worker",
        None,
      );
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/"));
    let settings =
      eukhe_core::settings::SettingsManager::create(cwd.as_path(), &self.options.agent_dir);
    let eukhe_core::settings::IdleEviction::Minutes(threshold) = settings.get_idle_eviction()
    else {
      return response_success(Some(command_id), type_name, None);
    };
    if idle_minutes.is_some_and(|reported| reported != threshold) {
      return response_success(Some(command_id), type_name, None);
    }
    let Ok(fence) = Arc::clone(&resident.inflight).try_acquire_many_owned(
      u32::try_from(crate::backpressure::WORKER_INFLIGHT_CAPACITY)
        .expect("in-flight capacity fits u32"),
    ) else {
      return response_success(Some(command_id), type_name, None);
    };
    match self
      .stop_worker_releasing(&resident, Some(fence), StopRoute::Shutdown)
      .await
    {
      Ok(_outcome) => {
        self.log_line(&format!(
          "session worker {} passivated idle (idleEvictionMinutes={threshold})",
          resident.worker_id
        ));
        response_success(Some(command_id), type_name, None)
      }
      Err(error) => response_failure(
        Some(command_id),
        type_name,
        &format!("Idle passivation stop failed: {error:#}"),
        None,
      ),
    }
  }

  pub(crate) async fn stop_worker(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
  ) -> anyhow::Result<StopOutcome> {
    self
      .stop_worker_releasing(resident, None, StopRoute::Shutdown)
      .await
  }

  pub(crate) async fn stop_unanswering_worker(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
  ) -> anyhow::Result<StopOutcome> {
    let session_file = resident.descriptor.lock().await.session_file.clone();
    if let Some(session_file) = &session_file {
      self.interrupted_runs.declare(
        session_file,
        InterruptedRun::Unresponsive {
          after_ms: timeouts::derived().stop_grace_ms,
        },
      );
    }
    self
      .stop_worker_releasing(resident, None, StopRoute::Signal)
      .await
  }

  async fn stop_worker_releasing(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    fence: Option<tokio::sync::OwnedSemaphorePermit>,
    route: StopRoute,
  ) -> anyhow::Result<StopOutcome> {
    self
      .persist_stop_tombstone(resident, crate::stop_cleanup::StopIntent::PreserveArchive)
      .await?;
    resident.intentional_stop.store(true, Ordering::SeqCst);
    resident.note_retired();
    drop(fence);
    let outcome = match route {
      StopRoute::Shutdown => self.shut_down_within_grace(resident).await,
      StopRoute::Signal => self.escalate_stop(resident, RoutedStop::Missed).await,
    };
    let ephemeral = self.finalize_stop_if_owned(resident).await;
    self.registry.remove(&resident.worker_id).await;
    self.registry.forget(&resident.worker_id).await;
    self.broadcast_heartbeats_changed();
    self
      .passivate_roster_worker(&resident.worker_id, ephemeral)
      .await;
    Ok(outcome)
  }

  async fn finalize_stop_if_owned(self: &Arc<Self>, resident: &Arc<ResidentWorker>) -> bool {
    let ephemeral = resident.descriptor.lock().await.owner_client_id.is_some();
    if ephemeral {
      self.finalize_owned_stop(resident).await;
    }
    ephemeral
  }

  #[tracing::instrument(skip_all, fields(worker_id = %resident.worker_id))]
  pub(super) async fn shut_down_within_grace(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
  ) -> StopOutcome {
    let routed = match self
      .route_command_typed(
        resident,
        "shutdown",
        json!({}),
        timeouts::derived().stop_grace_ms,
        RouteAdmission::Control,
      )
      .await
    {
      Ok(response) if response.success => RoutedStop::Settled,
      Ok(response) => {
        self.log_line(&format!(
          "session worker {} shutdown route refused: {:?}",
          resident.worker_id, response.error
        ));
        RoutedStop::Missed
      }
      Err(error) => {
        self.log_line(&format!(
          "session worker {} shutdown route failed: {error:#}",
          resident.worker_id
        ));
        RoutedStop::Missed
      }
    };
    self.escalate_stop(resident, routed).await
  }

  async fn escalate_stop(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    routed: RoutedStop,
  ) -> StopOutcome {
    match (self.retire_worker_after_stop(resident).await, routed) {
      (false, RoutedStop::Settled | RoutedStop::Missed) => StopOutcome::Survived,
      (true, RoutedStop::Settled) => StopOutcome::Settled,
      (true, RoutedStop::Missed) => {
        self.log_line(&format!(
                    "session worker {} missed the {}ms stop grace and was killed with its process group; the effects of its in-flight work are unknown",
                    resident.worker_id,
                    timeouts::derived().stop_grace_ms
                ));
        StopOutcome::ForcedEffectsUnknown
      }
    }
  }

  pub(super) async fn retire_worker_after_stop(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
  ) -> bool {
    let (pid, start_id, worker_socket, recovery_journal_path) = {
      let descriptor = resident.descriptor.lock().await;
      (
        descriptor.pid as u32,
        descriptor.process_start_id.clone(),
        std::path::PathBuf::from(&descriptor.socket_path),
        descriptor.recovery_journal_path.clone(),
      )
    };
    match crate::boot_reap::stop_process(pid, start_id.clone()).await {
      crate::boot_reap::ReapOutcome::Survived => {
        self.log_line(&format!(
                    "session worker {} survived the shutdown escalation; descriptor tombstoned for the next boot",
                    resident.worker_id
                ));
        false
      }
      crate::boot_reap::ReapOutcome::AlreadyGone
      | crate::boot_reap::ReapOutcome::Term
      | crate::boot_reap::ReapOutcome::Kill => {
        if crate::boot_reap::is_unix_socket_file(&worker_socket) {
          let _ = std::fs::remove_file(&worker_socket);
        }
        if recovery_journal_owner_is_gone(
          crate::lease::is_process_alive(pid).ok(),
          start_id.as_deref(),
          crate::lease::get_process_start_id(pid).as_deref(),
        ) {
          let _ = std::fs::remove_file(&recovery_journal_path);
        }
        let _ = std::fs::remove_file(&resident.descriptor_path);
        let _ = crate::descriptor::clear_identity_pending(&resident.descriptor_path);
        true
      }
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopRoute {
  Shutdown,
  Signal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoutedStop {
  Settled,
  Missed,
}

fn recovery_journal_owner_is_gone(
  process_alive: Option<bool>,
  expected_start_id: Option<&str>,
  current_start_id: Option<&str>,
) -> bool {
  match (process_alive, expected_start_id, current_start_id) {
    (Some(false), _, _) => true,
    (Some(true), Some(expected), Some(current)) => expected != current,
    (Some(true), None, _) | (Some(true), _, None) | (None, _, _) => false,
  }
}

pub(super) async fn probe_worker_socket(
  worker_id: &str,
  socket_path: &Path,
  connect_deadline: tokio::time::Instant,
) -> Result<()> {
  loop {
    if socket::can_connect(socket_path, Duration::from_millis(WORKER_CONNECT_PROBE_MS)).await {
      return Ok(());
    }
    if tokio::time::Instant::now() >= connect_deadline {
      return Err(anyhow!(
        "session worker {worker_id} did not come up in time"
      ));
    }
    tokio::time::sleep(Duration::from_millis(WORKER_CONNECT_BACKOFF_MS)).await;
  }
}

pub(super) fn worker_connect_deadline() -> tokio::time::Instant {
  let timeout_ms = std::env::var(WORKER_CONNECT_TIMEOUT_ENV)
    .ok()
    .and_then(|raw| raw.trim().parse::<u64>().ok())
    .filter(|ms| *ms > 0)
    .unwrap_or(DEFAULT_WORKER_CONNECT_TIMEOUT_MS);
  let now = tokio::time::Instant::now();
  now
    .checked_add(Duration::from_millis(timeout_ms))
    .unwrap_or_else(|| now + Duration::from_millis(DEFAULT_WORKER_CONNECT_TIMEOUT_MS))
}

impl Supervisor {
  pub(super) fn connect_deadline(&self) -> tokio::time::Instant {
    let budget = *self
      .worker_connect_budget
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    match budget {
      Some(budget) => tokio::time::Instant::now() + budget,
      None => worker_connect_deadline(),
    }
  }

  #[cfg(test)]
  pub(crate) fn pin_worker_connect_budget_for_tests(&self, budget: Duration) {
    *self
      .worker_connect_budget
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(budget);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::descriptor::persist_worker;

  fn supervisor_in(dir: &Path) -> Arc<Supervisor> {
    let agent_dir = dir.join("agent");
    std::fs::create_dir_all(&agent_dir).unwrap();
    Arc::new(
      Supervisor::new(crate::supervisor::SupervisorOptions {
        socket_path: dir.join("daemon.sock"),
        agent_dir,
      })
      .expect("supervisor"),
    )
  }

  fn reaped_pid() -> u32 {
    let mut child = std::process::Command::new("true")
      .spawn()
      .expect("spawn true");
    let pid = child.id();
    let _ = child.wait();
    pid
  }

  #[test]
  fn recovery_journal_retirement_requires_positive_owner_death_evidence() {
    for (alive, expected, current, gone) in [
      (Some(false), None, None, true),
      (Some(true), Some("old"), Some("new"), true),
      (Some(true), Some("same"), Some("same"), false),
      (Some(true), None, Some("current"), false),
      (Some(true), Some("expected"), None, false),
      (Some(true), None, None, false),
      (None, Some("old"), Some("new"), false),
      (None, None, None, false),
    ] {
      assert_eq!(
        recovery_journal_owner_is_gone(alive, expected, current),
        gone,
        "liveness={alive:?}, expected={expected:?}, current={current:?}"
      );
    }
  }

  #[tokio::test]
  async fn the_provably_gone_retire_removes_the_recovery_journal() {
    let dir = tempfile::tempdir().expect("temp dir");
    let supervisor = supervisor_in(dir.path());
    let descriptor_dir = supervisor.descriptor_dir.clone();
    std::fs::create_dir_all(&descriptor_dir).expect("descriptor dir");
    let pid = reaped_pid();
    let journal_path = descriptor_dir.join("w-gone.recovery.jsonl");
    std::fs::write(&journal_path, "{}\n").expect("journal");
    let unowned_journal = descriptor_dir.join("w-unowned.recovery.jsonl");
    let unknown_journal = descriptor_dir.join("w-unknown.recovery.jsonl");
    let retained = b"{\"queued\":\"durable work\"}\n";
    std::fs::write(&unowned_journal, retained).expect("unowned journal");
    std::fs::write(&unknown_journal, retained).expect("unknown journal");
    std::fs::write(descriptor_dir.join("w-unknown.json"), "not json")
      .expect("unverifiable descriptor");
    let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
        "version": 2,
        "workerId": "w-gone",
        "pid": pid,
        "socketPath": "/tmp/w-gone.sock",
        "recoveryJournalPath": journal_path.to_string_lossy(),
        "supervisorSocketPath": supervisor.options.socket_path.to_string_lossy(),
        "authenticationToken": "token",
        "rootActiveSessionId": "w-gone",
        "createdAt": "2026-10-07T00:00:00Z",
        "updatedAt": "2026-10-07T00:00:00Z",
        "lifecycle": "ready",
        "createCommand": {},
        "consecutiveFailures": 0,
    }))
    .expect("descriptor");
    let descriptor_path = descriptor_dir.join("w-gone.json");
    persist_worker(&descriptor_path, &descriptor).expect("descriptor persisted");
    let resident = ResidentWorker::new("w-gone".to_string(), descriptor, descriptor_path.clone());

    supervisor.retire_worker_after_stop(&resident).await;

    assert!(
      !journal_path.exists(),
      "the journal dies with the descriptor"
    );
    assert!(!descriptor_path.exists());
    assert_eq!(std::fs::read(unowned_journal).unwrap(), retained);
    assert_eq!(std::fs::read(unknown_journal).unwrap(), retained);
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn a_wedged_worker_is_killed_with_its_group_after_the_grace() {
    use std::io::BufRead as _;

    let dir = tempfile::tempdir().expect("temp dir");
    let supervisor = supervisor_in(dir.path());
    let descriptor_dir = supervisor.descriptor_dir.clone();
    std::fs::create_dir_all(&descriptor_dir).expect("descriptor dir");
    let mut command = std::process::Command::new("sh");
    command
      .args([
        "-c",
        "trap '' TERM; sleep 60 & echo $!; setsid sleep 60 & echo $!; wait",
      ])
      .stdout(std::process::Stdio::piped());
    eukhe_core::platform::process::set_new_process_group(&mut command);
    let mut worker = command.spawn().expect("spawn the wedged stand-in");
    let pid = worker.id();
    let mut stdout = std::io::BufReader::new(worker.stdout.take().expect("stdout"));
    let mut read_pid = || {
      let mut line = String::new();
      stdout.read_line(&mut line).expect("a descendant pid");
      line.trim().parse::<u32>().expect("a pid")
    };
    let grandchild = read_pid();
    let own_group = read_pid();
    while eukhe_core::platform::process::process_group_id(own_group)
      != i32::try_from(own_group).ok()
    {
      tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
        "version": 2,
        "workerId": "w-wedged",
        "pid": pid,
        "processStartId": crate::lease::get_process_start_id(pid),
        "socketPath": dir.path().join("w-wedged.sock").to_string_lossy(),
        "recoveryJournalPath": descriptor_dir.join("w-wedged.recovery.jsonl").to_string_lossy(),
        "supervisorSocketPath": supervisor.options.socket_path.to_string_lossy(),
        "authenticationToken": "token",
        "rootActiveSessionId": "w-wedged",
        "createdAt": "2026-10-13T00:00:00Z",
        "updatedAt": "2026-10-13T00:00:00Z",
        "lifecycle": "ready",
        "createCommand": {},
        "consecutiveFailures": 0,
    }))
    .expect("descriptor");
    let resident = ResidentWorker::new(
      "w-wedged".to_string(),
      descriptor,
      descriptor_dir.join("w-wedged.json"),
    );
    let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::channel(8);
    *resident.cmd_tx.lock().await = Some(cmd_tx);

    let started = std::time::Instant::now();
    let outcome = supervisor.shut_down_within_grace(&resident).await;
    let elapsed = started.elapsed();

    assert_eq!(outcome, StopOutcome::ForcedEffectsUnknown);
    assert!(
      elapsed < Duration::from_millis(timeouts::derived().stop_grace_ms) + Duration::from_secs(5),
      "the stop outlived its grace: {elapsed:?}"
    );
    assert!(!crate::lease::is_process_alive(pid).unwrap_or(true));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    for descendant in [grandchild, own_group] {
      while crate::lease::is_process_alive(descendant).unwrap_or(true) {
        assert!(
          std::time::Instant::now() < deadline,
          "descendant {descendant} survived the stop"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
      }
    }
    let _ = worker.wait();
  }
}

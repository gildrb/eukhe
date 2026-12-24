use super::interrupted_runs::InterruptedRun;
use super::restart_budget::RestartVerdict;
use super::routing::{fail_unsent_request, WORKER_SOCKET_CLOSED};
use super::{
  anyhow, bail, connect_transport, create_command_payload, json, mpsc, persist_worker,
  persist_worker_at, probe_worker_socket, util, write_frame, Arc, Child, ClientRouting, Context,
  DaemonWorkerDescriptor, DaemonWorkerLifecycle, Duration, Ordering, PathBuf, PrivateFrameReader,
  ResidentWorker, Result, RouteAdmission, Supervisor, TempSync, TypedCreateRejection, Value,
  WorkerReply, WorkerRequest, DEFAULT_PRIVATE_FRAME_LIMITS, WORKER_AUTH_FLOOR_MS,
};
use crate::lease::is_process_alive;
use crate::registry::WorkerRelay;
use crate::timeouts::{self, RESTART_BASE_BACKOFF_MS, RESTART_GIVE_UP_AFTER};
use crate::worker::OutboundType;
use eukhe_bend::rules::restart_turn::GaveUp;
use std::borrow::Cow;

/// The routing fields of a worker `session_event` frame, read straight off
/// the payload bytes (no tree); the bytes then ride to the attached
/// clients untouched.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionEventRouting<'a> {
  #[serde(borrow, default)]
  active_session_id: Option<Cow<'a, str>>,
  #[serde(borrow, default)]
  event: Option<SessionEventHead<'a>>,
}

/// The event fields the abort supervision reads.
#[derive(serde::Deserialize)]
struct SessionEventHead<'a> {
  #[serde(rename = "type", default)]
  kind: Option<SessionEventKind>,
  #[serde(borrow, default)]
  reason: Option<&'a serde_json::value::RawValue>,
}

/// The session event types the abort supervision acts on.
#[derive(serde::Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum SessionEventKind {
  CompactionStart,
  CompactionEnd,
  AgentStart,
  #[serde(other)]
  Other,
}

/// The session address of a worker `side_question_event`,
/// `editor_permission` or `state_tree_update` frame.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionAddress<'a> {
  #[serde(borrow, default)]
  active_session_id: Option<Cow<'a, str>>,
}

/// The active session an event frame addresses, when it names one.
fn session_address(payload: &[u8]) -> Option<String> {
  serde_json::from_slice::<SessionAddress<'_>>(payload)
    .ok()
    .and_then(|address| address.active_session_id)
    .map(Cow::into_owned)
}

/// Stop a process holding a worker endpoint; `false` means it survived.
async fn stop_worker_process(pid: u32, start_id: Option<String>) -> bool {
  crate::boot_reap::stop_process(pid, start_id).await != crate::boot_reap::ReapOutcome::Survived
}

/// A failed/cancelled authentication must close both pump-owned socket halves.
struct PreAuthPumps {
  writer: tokio::task::JoinHandle<()>,
  reader: tokio::task::JoinHandle<()>,
  resident: Arc<ResidentWorker>,
  epoch: u64,
  installed: bool,
}

impl Drop for PreAuthPumps {
  fn drop(&mut self) {
    if !self.installed {
      self.writer.abort();
      self.reader.abort();
      self.resident.note_connection_lost(self.epoch);
      let resident = Arc::clone(&self.resident);
      tokio::spawn(async move {
        resident
          .pending
          .lock()
          .await
          .retain(|_, reply| !reply.is_closed());
      });
    }
  }
}
/// The adopted-worker liveness poll used only where the kernel exit watch
/// cannot register (no pidfd, descriptor exhaustion).
const ADOPTED_EXIT_FALLBACK_POLL: Duration = Duration::from_secs(30);

impl Supervisor {
  /// Watch a worker process: on unexpected exit, restart with backoff.
  /// Each crash and each failed relaunch counts against the worker's
  /// restart budget; past the budget, the worker is given up.
  pub(crate) fn spawn_monitor(
    self: &Arc<Self>,
    resident: Arc<ResidentWorker>,
    child: Option<Child>,
    adopted_pid: u64,
  ) {
    let supervisor = Arc::clone(self);
    tokio::spawn(async move {
      supervisor.watch_worker(resident, child, adopted_pid).await;
    });
  }

  pub(super) async fn watch_worker(
    self: Arc<Self>,
    resident: Arc<ResidentWorker>,
    mut child: Option<Child>,
    adopted_pid: u64,
  ) {
    // Only the initial watch can be an adoption. Once that process
    // exits every attempt either returns a child or leaves no watch.
    if child.is_none() && adopted_pid != 0 {
      if let Err(error) = eukhe_core::platform::process::wait_for_exit(adopted_pid as u32).await {
        // The slow fallback, only where the kernel exit watch
        // cannot register.
        self.log_line(&format!(
          "session worker {}: kernel exit watch unavailable ({error}); polling liveness every {}s",
          resident.worker_id,
          ADOPTED_EXIT_FALLBACK_POLL.as_secs()
        ));
        loop {
          match is_process_alive(adopted_pid as u32) {
            Ok(true) => {}
            Ok(false) => break,
            Err(error) => {
              self.log_line(&format!(
                "session worker {}: liveness probe failed ({error}); keeping the exit watch",
                resident.worker_id
              ));
            }
          }
          tokio::time::sleep(ADOPTED_EXIT_FALLBACK_POLL).await;
        }
      }
      // A relaunch elsewhere (update abandon, retry) took over the
      // resident with a new process, which owns the group journal.
      if resident.descriptor.lock().await.pid != adopted_pid {
        return;
      }
      self.reap_worker_groups(&resident).await;
      if self.is_stopping(&resident) {
        return;
      }
    }
    loop {
      if let Some(mut child) = child.take() {
        let pid = child.id().map(u64::from);
        let status = child.wait().await;
        // Every exit, a stop's too: the commands the worker still
        // ran die with it.
        if pid == Some(resident.descriptor.lock().await.pid) {
          self.reap_worker_groups(&resident).await;
        }
        if resident.intentional_stop.load(Ordering::SeqCst)
          || self.shutting_down.load(Ordering::SeqCst)
        {
          self.log_line(&format!(
            "session worker {} stopped intentionally (status {status:?})",
            resident.worker_id
          ));
          return;
        }
      }
      self.close_children_of_dead_parent(&resident).await;
      // A worker that gave its session up recorded why: the typed
      // failure is what clients and parents read while it revives.
      let failure = {
        let journal_path = resident
          .descriptor
          .lock()
          .await
          .recovery_journal_path
          .clone();
        crate::journal::WorkerRecoveryJournal::read_failure(std::path::Path::new(&journal_path))
      };
      if let Some(failure) = &failure {
        let mut descriptor = resident.descriptor.lock().await;
        descriptor.last_error = Some(failure.to_string());
        descriptor.last_failure_at = Some(util::now_iso());
        if let Err(error) = persist_worker(&resident.descriptor_path, &descriptor) {
          self.log_line(&format!(
            "session worker {} last-failure persist failed: {error:#}",
            resident.worker_id
          ));
        }
      }
      let verdict = resident
        .restart_budget
        .lock()
        .await
        .on_failure(std::time::Instant::now());
      let (failures, backoff) = match verdict {
        RestartVerdict::Relaunch { failure, backoff } => (failure, backoff),
        RestartVerdict::GiveUp { failures } => {
          if self.is_stopping(&resident) {
            return;
          }
          let run = InterruptedRun::CrashLoop { failures };
          let session_file = resident.descriptor.lock().await.session_file.clone();
          let next = session_file
            .as_deref()
            .map_or(GaveUp::Retire, |session_file| {
              self.interrupted_runs.give_up(session_file, run)
            });
          match next {
            GaveUp::Relaunch => {
              resident.restart_budget.lock().await.clear();
              self.log_line(&format!(
                                "session worker {} failed {failures} times in the restart window; relaunching it to continue its turn",
                                resident.worker_id
                            ));
              (failures, Duration::from_millis(RESTART_BASE_BACKOFF_MS))
            }
            GaveUp::Retire => {
              self.retire_given_up_worker(&resident, failures, run).await;
              return;
            }
          }
        }
      };
      resident.descriptor.lock().await.consecutive_failures = u64::from(failures);
      let cause = failure.map_or_default(|failure| format!(" ({failure})"));
      self.log_line(&format!(
                "session worker {} exited unexpectedly{cause}; restarting in {}ms (failure {failures}/{RESTART_GIVE_UP_AFTER})",
                resident.worker_id,
                backoff.as_millis()
            ));
      tokio::time::sleep(backoff).await;
      child = self.relaunch_after_backoff(&resident).await;
      if child.is_none() && self.is_stopping(&resident) {
        return;
      }
    }
  }

  /// Never relaunch beside an earlier process that survived its stop:
  /// stop it first. A survivor and a failed launch both leave no process
  /// to watch and count as the next failure (user decision Q10).
  async fn relaunch_after_backoff(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
  ) -> Option<Child> {
    let survivor = resident.survivor.lock().await.clone();
    if let Some((survivor_pid, start_id)) = survivor {
      if !stop_worker_process(survivor_pid, start_id).await {
        self.log_line(&format!(
                    "session worker {}: the earlier process {survivor_pid} survived its stop again; no relaunch beside it",
                    resident.worker_id
                ));
        return None;
      }
      *resident.survivor.lock().await = None;
    }
    // No budget change on a successful relaunch: a spawn that dies
    // fast counts as one more failure in the restart window.
    self
      .relaunch_worker(resident)
      .await
      .inspect_err(|error| {
        self.log_line(&format!(
          "worker {} relaunch failed: {error:#}",
          resident.worker_id
        ));
      })
      .ok()
  }

  pub(crate) fn is_stopping(&self, resident: &Arc<ResidentWorker>) -> bool {
    self.shutting_down.load(Ordering::SeqCst) || resident.intentional_stop.load(Ordering::SeqCst)
  }

  /// Give a crash-looping worker up for good (its run was declared
  /// interrupted: the next open of the session stops it and continues
  /// the turn by the same rule); the clients following the session see
  /// its turn end with the notice.
  async fn retire_given_up_worker(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    failures: u32,
    run: InterruptedRun,
  ) {
    let (journal_path, active_session_id) = {
      let mut descriptor = resident.descriptor.lock().await;
      descriptor.lifecycle = DaemonWorkerLifecycle::Failed;
      descriptor.consecutive_failures = u64::from(failures);
      descriptor.last_failure_at = Some(util::now_iso());
      (
        descriptor.recovery_journal_path.clone(),
        descriptor.root_active_session_id.clone(),
      )
    };
    loop {
      let persisted = {
        let descriptor = resident.descriptor.lock().await;
        persist_worker(&resident.descriptor_path, &descriptor)
      };
      match persisted {
        Ok(()) => break,
        Err(error) => {
          self.log_line(&format!(
            "session worker {} give-up verdict persist failed: {error:#}",
            resident.worker_id
          ));
          if self.is_stopping(resident) {
            return;
          }
          tokio::time::sleep(Duration::from_millis(100)).await;
        }
      }
    }
    self.end_followed_turn(&active_session_id, run);
    if let Err(error) = crate::journal::WorkerRecoveryJournal::settle_busy_records(
      std::path::Path::new(&journal_path),
      "worker_gave_up",
    ) {
      self.log_line(&format!(
        "session worker {} give-up journal settle failed: {error:#}",
        resident.worker_id
      ));
    }
    // The give-up is final: routes waiting out this worker's
    // replacement must fail fast instead of parking.
    resident.note_retired();
    self.registry.remove(&resident.worker_id).await;
    self.registry.forget(&resident.worker_id).await;
    self.broadcast_heartbeats_changed();
    let ephemeral = resident.descriptor.lock().await.owner_client_id.is_some();
    self
      .passivate_roster_worker(&resident.worker_id, ephemeral)
      .await;
    crate::boot_reap::reap_abandoned_workers(self, &resident.worker_id).await;
    self.log_line(&format!(
      "session worker {} failed after {failures} failures in the restart window",
      resident.worker_id
    ));
  }

  /// Kill the process groups the resident's exited worker still ran
  /// commands in (its group journal, `eukhe_types::platform::group_journal`),
  /// so no `bash` command outlives its worker: the run that resumes in
  /// the next worker reads the call as interrupted, and the command must
  /// not run on beside a retry. Runs on every exit before the session
  /// relaunches, and before every relaunch (a boot's revival of a worker
  /// that died with its supervisor).
  pub(super) async fn reap_worker_groups(&self, resident: &ResidentWorker) {
    let recovery = PathBuf::from(&resident.descriptor.lock().await.recovery_journal_path);
    let journal = crate::journal::group_journal_path(&recovery);
    // The identity reads may spawn `ps` (macOS): off the runtime.
    let reaped =
      tokio::task::spawn_blocking(move || eukhe_types::platform::group_journal::reap(&journal))
        .await;
    let worker_id = &resident.worker_id;
    match reaped {
            Ok(Ok(groups)) if groups.is_empty() => {}
            Ok(Ok(groups)) => self.log_line(&format!(
                "session worker {worker_id}: killed the process groups {groups:?} its commands left running"
            )),
            Ok(Err(error)) => self.log_line(&format!(
                "session worker {worker_id}: the process group journal reap failed: {error}"
            )),
            Err(error) => self.log_line(&format!(
                "session worker {worker_id}: the process group journal reap did not finish: {error}"
            )),
        }
  }

  /// Whether the supervisor is tearing down (long-lived daemon tasks
  /// poll this instead of holding their own shutdown wiring).
  pub(crate) fn is_shutting_down(&self) -> bool {
    self.shutting_down.load(Ordering::SeqCst)
  }

  /// Apply `update` to a copy of the resident's descriptor and persist it;
  /// the in-memory descriptor changes only when the write succeeds.
  pub(super) async fn update_worker_descriptor<T>(
    resident: &Arc<ResidentWorker>,
    sync: TempSync,
    update: impl FnOnce(&mut DaemonWorkerDescriptor) -> T,
  ) -> Result<T> {
    let mut descriptor = resident.descriptor.lock().await;
    let mut next = descriptor.clone();
    let output = update(&mut next);
    persist_worker_at(&resident.descriptor_path, &next, sync)?;
    *descriptor = next;
    Ok(output)
  }

  /// Spawn a fresh worker process, connect, and replay the durable create.
  pub(crate) async fn relaunch_worker(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
  ) -> Result<Child> {
    let _launch = self.replacement_gate.enter_launch().await;
    if self.is_stopping(resident) {
      return Err(anyhow!("supervisor is shutting down"));
    }
    resident.note_session_replaying();
    // The old worker is gone: what its commands left running dies
    // before the replacement resumes the run.
    self.reap_worker_groups(resident).await;
    self
      .declare_compaction_terminal(resident, || resident.compaction.observe_worker_gone())
      .await;
    let child = self
      .spawn_connected_worker(resident, TempSync::Synced)
      .await?;
    let (mut payload, injected_compaction_abort) = {
      let descriptor = resident.descriptor.lock().await;
      let mut payload = create_command_payload(&descriptor.create_command);
      let pending = {
        let mut journal = self
          .compaction_journal
          .lock()
          .expect("compaction journal lock");
        match journal.pending(&descriptor.root_active_session_id) {
          Ok(pending) => pending.cloned(),
          Err(error) => {
            self.log_line(&format!(
              "terminal compaction journal retry failed for {}: {error:#}",
              descriptor.root_active_session_id
            ));
            None
          }
        }
      };
      if let Some(record) = pending {
        payload["interruptedCompaction"] = serde_json::json!({
            "reason": record.reason,
            "sessionFile": record.session_file,
            "declaredAt": record.declared_at,
        });
        (payload, Some(descriptor.root_active_session_id.clone()))
      } else {
        (payload, None)
      }
    };
    // A run the supervisor ended itself (this worker hung, or its crash
    // loop was given up) stops with the replay instead of resuming.
    let session_file = resident.descriptor.lock().await.session_file.clone();
    let interrupted_run = session_file.and_then(|session_file| {
      let run = self.interrupted_runs.payload_for(&session_file)?;
      payload["interruptedRun"] = run.clone();
      Some((session_file, run))
    });
    let (mut child, response) = self.send_worker_create(resident, child, payload).await?;
    if self.is_stopping(resident) {
      // A shutdown raced the relaunch: stop the freshly spawned worker
      // instead of leaving it running with nobody supervising it.
      let _ = self
        .route_command_typed(
          resident,
          "shutdown",
          json!({}),
          timeouts::derived().stop_grace_ms,
          RouteAdmission::Control,
        )
        .await;
      let _ = child.kill().await;
      return Err(anyhow!("supervisor is shutting down"));
    }
    if !response.success {
      let _ = child.kill().await;
      return Err(match response.error_info {
        Some(error_info) => {
          let message = response.error.unwrap_or_default();
          let headline = message.lines().next().unwrap_or_default();
          self.log_line(&format!("relaunch create refused -- {headline}"));
          TypedCreateRejection {
            message,
            error_info,
          }
          .into()
        }
        None => anyhow!(
          "worker create failed on relaunch: {}",
          response.error.unwrap_or_default()
        ),
      });
    }
    if let Some((session_file, run)) = &interrupted_run {
      self.interrupted_runs.settle(
        session_file,
        &resident.worker_id,
        run,
        response.data.as_ref(),
      );
    }
    if let Some(root_active_session_id) = injected_compaction_abort {
      let persisted = response
        .data
        .as_ref()
        .and_then(|data| data.get("interruptedCompactionPersisted"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
      if persisted {
        if let Err(error) = self
          .compaction_journal
          .lock()
          .expect("compaction journal lock")
          .consume(&root_active_session_id)
        {
          self.log_line(&format!(
            "terminal compaction journal consume failed for {root_active_session_id}: {error:#}"
          ));
        }
      } else {
        self.log_line(&format!(
                    "terminal compaction disclosure did not persist for {root_active_session_id}; the record stays pending for the next replacement"
                ));
      }
    }
    if let Err(error) = Self::update_worker_descriptor(resident, TempSync::Synced, |descriptor| {
      descriptor.lifecycle = DaemonWorkerLifecycle::Ready;
      // The persisted failure count stays: the give-up cap and any
      // adoption decision read the real history, not a relaunch-blanked one.
    })
    .await
    {
      let _ = child.kill().await;
      return Err(error).context(format!(
        "persist the Ready descriptor for session worker {}",
        resident.worker_id
      ));
    }
    // The replayed create restored the session: routed client commands
    // may run against this worker again.
    resident.note_session_ready();
    {
      let descriptor = resident.descriptor.lock().await;
      self.record_session_binding(
        &resident.worker_id,
        descriptor.root_session_id.as_deref(),
        descriptor.session_file.as_deref(),
      );
    }
    Ok(child)
  }

  /// Every launch shares one deadline across the probe and connect.
  /// Never leave a spawned-but-unwired worker process behind.
  pub(super) async fn spawn_connected_worker(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    spawn_record_sync: TempSync,
  ) -> Result<Child> {
    let deadline = self.connect_deadline();
    let mut child = self
      .spawn_worker_process(resident, deadline, spawn_record_sync)
      .await?;
    if let Err(error) = self.connect_worker(resident, deadline).await {
      let _ = child.kill().await;
      return Err(error);
    }
    Ok(child)
  }

  pub(super) async fn spawn_worker_process(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    connect_deadline: tokio::time::Instant,
    spawn_record_sync: TempSync,
  ) -> Result<Child> {
    let (worker_socket, cwd, launch_env) = {
      let descriptor = resident.descriptor.lock().await;
      // The worker runs in the session's own cwd: a cwd that is gone
      // refuses the spawn (never `/`, never this supervisor's cwd).
      let cwd = crate::session_cwd::session_cwd(
        descriptor
          .create_command
          .rest
          .get("cwd")
          .and_then(Value::as_str),
      )?;
      let launch_env = crate::descriptor::worker_launch_env(
        &self.options.agent_dir,
        &self.options.socket_path.to_string_lossy(),
        &uuid::Uuid::new_v4().to_string(),
        &cwd,
        &descriptor,
      );
      (PathBuf::from(&descriptor.socket_path), cwd, launch_env)
    };

    let holder = eukhe_types::platform::transport::listener_pid(
      &worker_socket,
      eukhe_bend::rules::server_peer::PEER_RULES,
    )
    .await
    .with_context(|| {
      format!(
        "the endpoint {} of session worker {} is held; no worker spawns beside its holder",
        worker_socket.display(),
        resident.worker_id
      )
    })?;
    if let Some(pid) = holder {
      let start_id = (pid != 0 && pid != std::process::id())
        .then(|| crate::lease::get_process_start_id(pid))
        .flatten();
      let Some(start_id) = start_id else {
        bail!(
                    "the endpoint {} of session worker {} is held by a process this supervisor cannot identify (pid {pid}); no worker spawns beside it",
                    worker_socket.display(),
                    resident.worker_id
                );
      };
      if !stop_worker_process(pid, Some(start_id.clone())).await {
        *resident.survivor.lock().await = Some((pid, Some(start_id)));
        bail!(
                    "the process {pid} holding the endpoint {} of session worker {} survived its stop; no worker spawns beside it",
                    worker_socket.display(),
                    resident.worker_id
                );
      }
      self.log_line(&format!(
        "session worker {}: stopped the process {pid} still holding its endpoint before the spawn",
        resident.worker_id
      ));
    }

    let image = crate::platform::worker_image()?;
    let stderr_log_path =
      crate::worker_stderr::log_path(&self.options.agent_dir, &resident.worker_id);
    let stderr_log = crate::worker_stderr::open_for_spawn(&stderr_log_path)?;
    let mut command = image.command();
    command
      .arg("worker")
      .envs(launch_env)
      .stdin(std::process::Stdio::null())
      .stdout(std::process::Stdio::null())
      .stderr(std::process::Stdio::from(stderr_log));
    command.current_dir(&cwd);
    eukhe_core::platform::process::set_new_process_group(command.as_std_mut());
    crate::platform::set_allocator_options(command.as_std_mut());
    let mut child = command.spawn().with_context(|| {
      format!(
        "spawn session worker {} from {}",
        resident.worker_id,
        image.program.display()
      )
    })?;
    if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
      eprintln!("[supervisor] spawned worker pid {:?}", child.id());
    }
    if let Err(error) = Self::update_worker_descriptor(resident, spawn_record_sync, |descriptor| {
      let child_pid = child.id().unwrap_or(0);
      descriptor.pid = u64::from(child_pid);
      descriptor.process_start_id = crate::protocol::process_start_id(child_pid);
      descriptor.lifecycle = DaemonWorkerLifecycle::Starting;
      // The worker runs this supervisor's own image (the resolved
      // running executable), so it runs this build.
      descriptor.set_build_id(eukhe_build_info::DAEMON_BUILD_ID);
    })
    .await
    {
      let _ = child.kill().await;
      return Err(error).context(format!(
        "persist the spawn record for session worker {}",
        resident.worker_id
      ));
    }

    if let Err(error) =
      probe_worker_socket(&resident.worker_id, &worker_socket, connect_deadline).await
    {
      let _ = child.kill().await;
      return Err(crate::worker_stderr::not_ready_with_tail(
        error,
        &stderr_log_path,
      ));
    }
    Ok(child)
  }

  /// Connect to the worker socket, authenticate, and wire the request pump.
  /// The auth handshake must complete inside the remaining connect budget.
  pub(super) async fn connect_worker(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    connect_deadline: tokio::time::Instant,
  ) -> Result<()> {
    self
      .connect_worker_with_auth_floor(resident, connect_deadline, true)
      .await
  }

  pub(super) async fn connect_worker_for_stop(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    connect_deadline: tokio::time::Instant,
  ) -> Result<()> {
    self
      .connect_worker_with_auth_floor(resident, connect_deadline, false)
      .await
  }

  async fn connect_worker_with_auth_floor(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    connect_deadline: tokio::time::Instant,
    auth_floor: bool,
  ) -> Result<()> {
    let (socket_path, token) = {
      let descriptor = resident.descriptor.lock().await;
      (
        PathBuf::from(&descriptor.socket_path),
        descriptor.authentication_token.clone(),
      )
    };
    let stream = if auth_floor {
      connect_transport(&socket_path, eukhe_bend::rules::server_peer::PEER_RULES).await
    } else {
      tokio::time::timeout_at(
        connect_deadline,
        connect_transport(&socket_path, eukhe_bend::rules::server_peer::PEER_RULES),
      )
      .await
      .map_err(|_| anyhow!("Session worker timed out"))?
    }
    .with_context(|| format!("connect worker socket {}", socket_path.display()))?;
    let (reader, mut writer) = stream.split();
    let (cmd_tx, mut cmd_rx) =
      mpsc::channel::<WorkerRequest>(crate::backpressure::WORKER_INFLIGHT_CAPACITY);
    resident.pending.lock().await.clear();
    let events = self.events.clone();
    // The connection epoch ties both pumps to this connection: only they
    // may retire it, and a superseded connection ending late cannot.
    let connection_epoch = resident.note_connection_live();

    let writer_resident = Arc::downgrade(resident);
    let writer_pump = tokio::spawn(async move {
      while let Some(request) = cmd_rx.recv().await {
        let header = json!({
            "kind": "command",
            "requestId": request.request_id,
            "commandType": request.command_type,
        });
        let written = write_frame(
          &mut writer,
          &header,
          &serde_json::to_vec(&request.payload).unwrap_or_default(),
          DEFAULT_PRIVATE_FRAME_LIMITS,
        )
        .await;
        if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
          eprintln!(
            "[supervisor] wrote worker frame {}: {:?}",
            request.command_type,
            written
              .as_ref()
              .map(|()| "ok")
              .map_err(std::string::ToString::to_string)
          );
        }
        if written.is_err() {
          if let Some(resident) = writer_resident.upgrade() {
            fail_unsent_request(&resident, &request.request_id).await;
          }
          break;
        }
      }
      // Requests still queued when the pump ends were never written:
      // provably unsent, so they carry the same retryable failure.
      cmd_rx.close();
      if let Some(resident) = writer_resident.upgrade() {
        while let Ok(request) = cmd_rx.try_recv() {
          fail_unsent_request(&resident, &request.request_id).await;
        }
        resident.note_connection_lost(connection_epoch);
      }
    });
    // Reader: route responses to pending requests, forward session events.
    let reader_pump = {
      let reader_resident = Arc::clone(resident);
      let reader_supervisor = Arc::clone(self);
      tokio::spawn(async move {
        let mut reader = PrivateFrameReader::new(reader, DEFAULT_PRIVATE_FRAME_LIMITS);
        while let Ok(Some(frame)) = reader.read_frame().await {
          if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
            eprintln!(
              "[supervisor] worker frame: {:?}",
              frame.header.get("outboundType")
            );
          }
          let outbound = frame
            .header
            .get("outboundType")
            .and_then(Value::as_str)
            .and_then(OutboundType::parse);
          match outbound {
            Some(OutboundType::Response) => {
              let request_id = frame
                .header
                .get("requestId")
                .and_then(Value::as_str)
                .unwrap_or_default();
              if let Some(reply) = reader_resident.pending.lock().await.remove(request_id) {
                let relay = WorkerRelay {
                  success: frame.header.get("ok").and_then(Value::as_bool),
                  active_session_id: frame
                    .header
                    .get("activeSessionId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                  payload: frame.payload,
                };
                let _ = reply.send(WorkerReply::Relayed(relay));
              }
            }
            None => {}
            Some(OutboundType::SessionEvent) => {
              let Ok(SessionEventRouting {
                active_session_id,
                event,
              }) = serde_json::from_slice(&frame.payload)
              else {
                continue;
              };
              let active_session_id = active_session_id.map(Cow::into_owned);
              if let Some(event) =
                event.filter(|_| reader_resident.connection_is_current(connection_epoch))
              {
                match event.kind {
                  Some(SessionEventKind::CompactionStart) => match event.reason.map(|reason| {
                    serde_json::from_str::<eukhe_types::daemon::CompactionReason>(reason.get())
                  }) {
                    Some(Ok(reason)) => {
                      let carried_abort = reader_resident
                        .compaction
                        .arm(active_session_id.as_deref().unwrap_or_default(), reason);
                      if let Some(epoch) = carried_abort {
                        let supervisor = Arc::clone(&reader_supervisor);
                        let resident = Arc::clone(&reader_resident);
                        tokio::spawn(async move {
                          supervisor
                            .watch_unresolved_compaction_abort(resident, epoch)
                            .await;
                        });
                      }
                    }
                    Some(Err(error)) => reader_supervisor.log_line(&format!(
                      "a compaction_start carries no known reason: {error}"
                    )),
                    None => reader_supervisor.log_line("a compaction_start carries no reason"),
                  },
                  Some(SessionEventKind::CompactionEnd) => {
                    let clear_error = {
                      let mut journal = reader_supervisor
                        .compaction_journal
                        .lock()
                        .expect("compaction journal lock");
                      reader_resident.compaction.observe_end();
                      active_session_id
                        .as_deref()
                        .and_then(|active_session_id| journal.clear(active_session_id).err())
                    };
                    if let Some(error) = clear_error {
                      reader_supervisor.log_line(&format!(
                                            "terminal compaction journal clear failed for {active_session_id:?}: {error:#}"
                                        ));
                    }
                  }
                  Some(SessionEventKind::AgentStart) => reader_supervisor
                    .interrupted_runs
                    .run_started(&reader_resident.worker_id),
                  Some(SessionEventKind::Other) | None => {}
                }
              }
              if let Some(active_session_id) = active_session_id {
                reader_supervisor.publish_session_line(
                  &active_session_id,
                  &super::subscribers::event_line(frame.payload),
                );
              }
            }
            Some(OutboundType::SideQuestionEvent) => {
              if let Some(active_session_id) = session_address(&frame.payload) {
                reader_supervisor.publish_session_line(
                  &active_session_id,
                  &super::subscribers::event_line(frame.payload),
                );
              }
            }
            Some(OutboundType::EditorPermission) => {
              if let Some(active_session_id) = session_address(&frame.payload) {
                reader_supervisor.editor_subscribers.publish(
                  &active_session_id,
                  &super::subscribers::event_line(frame.payload),
                );
              }
            }
            Some(OutboundType::StateTreeUpdate) => {
              // Only the connections that subscribed to the
              // session's state tree get the worker's bytes.
              if let Some(active_session_id) = session_address(&frame.payload) {
                let outcome = reader_supervisor.state_tree_subscribers.publish(
                  &active_session_id,
                  &super::subscribers::event_line(frame.payload),
                );
                if !outcome.lagged.is_empty() {
                  reader_supervisor.log_line(&format!(
                                    "clients {} lagged on the state tree queue: frames dropped (session {active_session_id})",
                                    outcome.lagged.join(", ")
                                ));
                }
              }
            }
            Some(OutboundType::HeartbeatsChanged) => {
              let Ok(payload) = serde_json::from_slice::<Value>(&frame.payload) else {
                continue;
              };
              reader_resident
                .heartbeat_snapshot_generation
                .fetch_add(1, Ordering::Relaxed);
              let _ = events.send((ClientRouting::Broadcast, std::sync::Arc::new(payload)));
            }
            Some(OutboundType::CronChanged) => {
              reader_resident
                .cron_snapshot_generation
                .fetch_add(1, Ordering::Relaxed);
            }
          }
        }
        {
          let mut pending = reader_resident.pending.lock().await;
          if reader_resident.connection_is_current(connection_epoch) {
            pending.clear();
          }
        }
        reader_resident.note_connection_lost(connection_epoch);
        if reader_resident.connection_is_current(connection_epoch) {
          reader_supervisor
            .declare_compaction_terminal(&reader_resident, || {
              reader_resident.compaction.observe_worker_gone()
            })
            .await;
        }
      })
    };
    let mut pumps = PreAuthPumps {
      writer: writer_pump,
      reader: reader_pump,
      resident: Arc::clone(resident),
      epoch: connection_epoch,
      installed: false,
    };
    let auth_tx = cmd_tx.clone();

    let remaining_ms = connect_deadline
      .saturating_duration_since(tokio::time::Instant::now())
      .as_millis() as u64;
    let auth_budget_ms = if auth_floor {
      remaining_ms.max(WORKER_AUTH_FLOOR_MS)
    } else {
      if remaining_ms == 0 {
        return Err(anyhow!("Session worker timed out"));
      }
      remaining_ms
    };
    let response = self
      .route_command_on_typed(
        resident,
        auth_tx,
        "worker_auth",
        json!({
            "token": token,
            "supervisorGeneration": format!("sup:{}", std::process::id()),
            "supervisorPid": std::process::id(),
            "supervisorProcessStartId": crate::protocol::process_start_id(std::process::id()),
            "supervisorSocketPath": self.options.socket_path.to_string_lossy(),
            "workerInstanceId": None::<String>,
        }),
        auth_budget_ms,
        RouteAdmission::SupervisorInternal,
      )
      .await
      .map_err(|error| {
        // A handshake that never finishes is a launch failure, not a
        // route timeout: report it with the worker's stderr tail.
        let message = match error.to_string().as_str() {
          "Session worker timed out" => {
            format!(
              "session worker {} did not come up in time",
              resident.worker_id
            )
          }
          WORKER_SOCKET_CLOSED => format!(
            "session worker {} exited before its handshake finished",
            resident.worker_id
          ),
          _ => return error,
        };
        crate::worker_stderr::not_ready_with_tail(
          anyhow!(message),
          &crate::worker_stderr::log_path(&self.options.agent_dir, &resident.worker_id),
        )
      })?;
    if !response.success {
      return Err(anyhow!(
        "worker authentication failed: {}",
        response.error.unwrap_or_default()
      ));
    }
    resident
      .install_command_channel(connection_epoch, cmd_tx)
      .await;
    if auth_floor {
      self.spawn_responsiveness_probe(resident, connection_epoch);
    }
    // Peer-transport capability rides on the worker instance id (the TS
    // worker only advertises `direct_peer_transport` with one).
    let peer_transport_capable = response
      .data
      .as_ref()
      .and_then(|data| data.get("capabilities"))
      .and_then(Value::as_array)
      .is_some_and(|capabilities| {
        capabilities
          .iter()
          .any(|capability| capability == "direct_peer_transport")
      });
    resident
      .peer_transport_capable
      .store(peer_transport_capable, Ordering::SeqCst);
    pumps.installed = true;
    Ok(())
  }
}

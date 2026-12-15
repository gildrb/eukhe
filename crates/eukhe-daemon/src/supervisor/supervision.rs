//! Worker supervision: the watch loop, the restart backoff, and
//! the spawn/connect plumbing.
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
            // A cancelled auth future skips route_command_on's timed-out
            // cleanup. Its dropped oneshot receiver identifies only this
            // attempt's pending slot, without disturbing newer routes.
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
            // Adopted worker (no Child handle): park on the kernel's
            // exit notification for the pid. A previous relaunch that
            // produced no worker leaves pid 0 here - there is nothing
            // to watch, and a watch on pid 0 would report a phantom
            // exit; fall straight to the failure/backoff/relaunch arm
            // instead.
            if let Err(error) =
                eukhe_core::platform::process::wait_for_exit(adopted_pid as u32).await
            {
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
            // A hard-killed parent bypasses every worker-side close (#246's
            // teardowns never ran): the supervisor closes its resident RLM
            // children here, before the restart, so a relaunched parent
            // never resumes beside an orphaned child worker (TS children
            // die with the in-process parent).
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
                crate::journal::WorkerRecoveryJournal::read_failure(std::path::Path::new(
                    &journal_path,
                ))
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
                    // A stop that lands during the relaunch storm owns the
                    // terminal state: the give-up must not persist `Failed`
                    // over the stop's tombstone or recreate a descriptor the
                    // stop already deleted (the next boot would adopt a
                    // cleanly stopped worker as `GaveUp`).
                    if self.is_stopping(&resident) {
                        return;
                    }
                    // Nobody may be watching: the worker relaunches by
                    // itself, and its reopen stops the run this loop kept
                    // crashing in and continues the turn (or ends the run at
                    // the cap). The compiled core gives it up only when its
                    // last relaunch never opened the session or ended the
                    // turn at the cap.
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
            match crate::boot_reap::stop_process(survivor_pid, start_id).await {
                crate::boot_reap::ReapOutcome::Survived => {
                    self.log_line(&format!(
                            "session worker {}: the earlier process {survivor_pid} survived its stop again; no relaunch beside it",
                            resident.worker_id
                        ));
                    return None;
                }
                crate::boot_reap::ReapOutcome::AlreadyGone
                | crate::boot_reap::ReapOutcome::Term
                | crate::boot_reap::ReapOutcome::Kill => {
                    *resident.survivor.lock().await = None;
                }
            }
        }
        // No budget change on a successful relaunch: a spawn that dies
        // fast counts as one more failure in the restart window.
        self.relaunch_worker(resident)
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
        self.shutting_down.load(Ordering::SeqCst)
            || resident.intentional_stop.load(Ordering::SeqCst)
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
        // The give-up settles its own revival evidence (the storm
        // cycle's breaker): the journal's busy records are what a
        // later boot reads as "interrupted live work" — the
        // verdict that gave up must outlive them, or every boot
        // re-storms this same slot (the 12:00 → 17:07 recurrence).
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
        // The residency change lands in the scheduled-jobs
        // invalidation (TS `broadcastHeartbeatsChanged`: "every
        // daemon-owned scheduled-job mutation and worker residency
        // change"): the dead worker's durable jobs are passive from
        // here on, so a snapshot that excluded them while the
        // worker was live must not be served for the rest of the
        // refresh window.
        self.broadcast_heartbeats_changed();
        // The give-up settles the dead worker's rows exactly like
        // a stop (every owned non-ephemeral, non-queued row
        // passivates and keeps its model/thinking/cwd). No ledger
        // reseed, no transcript read.
        let ephemeral = resident.descriptor.lock().await.owner_client_id.is_some();
        self.passivate_roster_worker(&resident.worker_id, ephemeral)
            .await;
        // The exhausted-failure state must release the session
        // hold: a process this daemon spawned under the id that
        // outlived the failure loop keeps the session's runtime
        // lease and refuses every create for the file (the
        // zombie-holder incident). The belt reaps the id's
        // same-socket leftovers identity-gated; the last crashed
        // child is provably gone, and a dead holder's lease
        // self-heals on the next acquire.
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
        let reaped = tokio::task::spawn_blocking(move || {
            eukhe_types::platform::group_journal::reap(&journal)
        })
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
        // The replacement gate: a relaunch waits while an idle shutdown
        // decides (its create replay may resume a run), and a relaunch in
        // flight makes that shutdown busy.
        let _launch = self.replacement_gate.enter_launch().await;
        if self.is_stopping(resident) {
            return Err(anyhow!("supervisor is shutting down"));
        }
        // The replacement's create replay is pending: routed client
        // commands must wait for the replayed session (the replacement-
        // aware route gates on this until the replay answers).
        resident.note_session_replaying();
        // The old worker is gone: what its commands left running dies
        // before the replacement resumes the run.
        self.reap_worker_groups(resident).await;
        // The old worker is gone for good: a run with a pending abort is
        // declared terminal HERE, before the create payload is built, so
        // the journal record deterministically rides this replay even when
        // the dead connection's EOF is late (a stale reader declares
        // nothing).
        self.declare_compaction_terminal(resident, || resident.compaction.observe_worker_gone())
            .await;
        // The relaunch REPLACES an established, already-durable
        // descriptor: its spawn record keeps the synced persist (the
        // fresh create is the only launch class that rides the unsynced
        // TS `persistWorker` shape).
        let child = self
            .spawn_connected_worker(resident, TempSync::Synced)
            .await?;
        let (mut payload, injected_compaction_abort) = {
            let descriptor = resident.descriptor.lock().await;
            let mut payload = create_command_payload(&descriptor.create_command);
            // The abort supervision's pending terminal record rides the
            // create replay: the replacement worker discloses the aborted
            // run in the rebuilt transcript (the parity shape of its own
            // auto-abort rows), and the record is consumed by the reply.
            // A declaration whose durable write failed is retried here —
            // the replay is the point the record is needed — and a
            // still-failing write only logs: the replay proceeds without
            // the disclosure and the record stays retryable for a later
            // replacement.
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
                // `declaredAt` is the disclosure row's identity: the
                // replacement stamps its persisted entry with it, so a
                // replay of the same declaration is idempotent even when
                // the previous replacement died between persisting the
                // row and the create reply that consumes the record.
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
            // Same rule as the route error above: a worker whose create
            // replay failed must not be left running. A typed rejection
            // relays verbatim and logs the conflict like the launch path.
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
        // The create replay consumed the terminal record when the
        // disclosure it carried is durable (persisted by this replay, or
        // already held by the rebuilt transcript): it never replays again
        // (a later relaunch would duplicate the disclosure row). A replay
        // whose persist failed keeps the record pending — the next
        // replacement retries it, the same recovery the journal's
        // retryable declarations use. A missing flag on the reply is
        // treated as not-persisted: the record survives a worker that
        // did not answer the question.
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
        if let Err(error) =
            Self::update_worker_descriptor(resident, TempSync::Synced, |descriptor| {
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
        // The replacement is identity-complete and its session replay
        // answered: record the binding now. The replacement's boot
        // registration carries no session id (it races the create), so its
        // record supersedes nothing - this is the record that retargets
        // every stale client id at the replacement, delivered exactly
        // when the replacement can actually serve them.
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
        // One env definition for spawn and for the update roster's
        // `launch_env` row (spec §8: "env snapshot to respawn the worker
        // identically").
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

        // Never spawn beside a live holder of the worker's endpoint: a
        // worker whose stop failed and that still runs keeps it (on Linux
        // an abstract name the kernel frees only when that process exits),
        // so the new worker could not bind and the probe below would reach
        // the old process. The client rule names the holder (this uid,
        // and at an abstract endpoint the pid its record names), which
        // gets the identity-gated SIGTERM -> SIGKILL escalation; the spawn
        // goes on only once it is gone, so two workers never serve one
        // endpoint. A holder that survives becomes the resident's
        // survivor: the monitor stops it again before its next relaunch.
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
            match crate::boot_reap::stop_process(pid, Some(start_id.clone())).await {
                crate::boot_reap::ReapOutcome::Survived => {
                    *resident.survivor.lock().await = Some((pid, Some(start_id)));
                    bail!(
                        "the process {pid} holding the endpoint {} of session worker {} survived its stop; no worker spawns beside it",
                        worker_socket.display(),
                        resident.worker_id
                    );
                }
                crate::boot_reap::ReapOutcome::AlreadyGone
                | crate::boot_reap::ReapOutcome::Term
                | crate::boot_reap::ReapOutcome::Kill => {
                    self.log_line(&format!(
                        "session worker {}: stopped the process {pid} still holding its endpoint before the spawn",
                        resident.worker_id
                    ));
                }
            }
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
            // The worker's stderr lands in its per-worker log (not the
            // supervisor's inherited stderr, which a detached supervisor
            // never had): the launch failure errors below tail this file.
            .stderr(std::process::Stdio::from(stderr_log));
        command.current_dir(&cwd);
        // Detached and window-hidden, the TS worker spawn
        // (`spawnHidden(..., { detached: true })`): the worker leaves the
        // supervisor's console group and shows no fresh console.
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
        if let Err(error) =
            Self::update_worker_descriptor(resident, spawn_record_sync, |descriptor| {
                // Capture the child's start identity alongside its pid (TS
                // `getProcessStartId(childPid)` at spawn): the identity-aware
                // holder checks can only recognize a recycled pid when the
                // descriptor carries the start id the original holder had.
                let child_pid = child.id().unwrap_or(0);
                descriptor.pid = u64::from(child_pid);
                descriptor.process_start_id = crate::protocol::process_start_id(child_pid);
                descriptor.lifecycle = DaemonWorkerLifecycle::Starting;
                // The worker runs this supervisor's own image (the resolved
                // running executable), so it runs this build.
                descriptor.set_build_id(eukhe_build_info::DAEMON_BUILD_ID);
                // The spawn record's durability is per launch class
                // (`spawn_record_sync`): a fresh create rides the TS
                // `persistWorker` shape — the atomic rename without the
                // pre-rename fsync (TS's `writeFileAtomicSync` fsync is
                // opt-in and the descriptor family never requests it) — and
                // the create-completion persist (`launch_worker`'s
                // post-create write) re-establishes the durable write as the
                // metadata-survival barrier. A relaunch REPLACES an
                // established, already-durable descriptor: it keeps the
                // synced persist, because a torn unsynced replacement would
                // lose the descriptor's whole payload — the recovery journal
                // pointer and the durable create command the next boot's
                // revival replays.
            })
            .await
        {
            let _ = child.kill().await;
            return Err(error).context(format!(
                "persist the spawn record for session worker {}",
                resident.worker_id
            ));
        }

        // Probe the worker socket until it accepts connections. A worker that
        // never comes up inside the connect budget is killed here so a stuck
        // child never outlives its failed launch (TS `connectWorker` throws
        // `DaemonWorkerProbeTimeoutError` and the launch failure path stops
        // the worker).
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
        self.connect_worker_with_auth_floor(resident, connect_deadline, true)
            .await
    }

    pub(super) async fn connect_worker_for_stop(
        self: &Arc<Self>,
        resident: &Arc<ResidentWorker>,
        connect_deadline: tokio::time::Instant,
    ) -> Result<()> {
        self.connect_worker_with_auth_floor(resident, connect_deadline, false)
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
        // Bounded at the in-flight capacity (the admission seam in
        // `route_command` refuses or waits before enqueueing): no
        // unbounded channel remains on the request path, and a wedged
        // writer can park at most this many frames.
        let (cmd_tx, mut cmd_rx) =
            mpsc::channel::<WorkerRequest>(crate::backpressure::WORKER_INFLIGHT_CAPACITY);
        resident.pending.lock().await.clear();
        let events = self.events.clone();
        // The connection epoch ties both pumps to this connection: only they
        // may retire it, and a superseded connection ending late cannot.
        let connection_epoch = resident.note_connection_live();

        // Writer pump: send command frames. It holds only a weak resident
        // reference: a strong one would keep `cmd_tx` (inside the resident)
        // alive and park this pump forever, leaking the worker socket after
        // the resident is dropped (the pump exits via `recv() == None` when
        // the last sender drops).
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
                    // The frame never fully reached the worker (a dead or
                    // mid-replacement socket): resolve the request with the
                    // unambiguous not-connected failure so a
                    // replacement-aware route may safely retry it.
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
                    let request_id = frame
                        .header
                        .get("requestId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if outbound == Some(OutboundType::Response) {
                        // The response rides as bytes: the supervisor's
                        // client-facing route splices the client's command
                        // id in front of the worker's own line instead of
                        // parsing, deep-cloning and re-serializing the
                        // whole tree; the small scalars the route's
                        // bookkeeping reads (success, the attach's active
                        // session) travel in the frame's routing header.
                        // Callers that read the response parse it back
                        // through `WorkerReply::typed`.
                        if let Some(reply) =
                            reader_resident.pending.lock().await.remove(&request_id)
                        {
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
                        continue;
                    }
                    match outbound {
                        Some(OutboundType::Response) | None => {}
                        Some(OutboundType::SessionEvent) => {
                            let Ok(SessionEventRouting {
                                active_session_id,
                                event,
                            }) = serde_json::from_slice(&frame.payload)
                            else {
                                continue;
                            };
                            let active_session_id = active_session_id.map(Cow::into_owned);
                            // The abort supervision rides the forwarded events:
                            // `compaction_start` arms the supervisor-visible
                            // token, a settled `compaction_end` clears it (and
                            // any pending terminal record — the worker landed
                            // the outcome itself, so a replacement must never
                            // replay it).
                            // Only the live connection's frames may drive the
                            // token: a superseded connection still draining
                            // must not arm over — or settle — the replacement
                            // connection's run. The journal lock spans the
                            // token settle and the record clear, pairing with
                            // `declare_compaction_terminal`'s take-then-write
                            // under the same lock.
                            if let Some(event) = event
                                .filter(|_| reader_resident.connection_is_current(connection_epoch))
                            {
                                match event.kind {
                                    Some(SessionEventKind::CompactionStart) => match event
                                        .reason
                                        .map(|reason| {
                                            serde_json::from_str::<
                                                eukhe_types::daemon::CompactionReason,
                                            >(
                                                reason.get()
                                            )
                                        }) {
                                        Some(Ok(reason)) => {
                                            let carried_abort = reader_resident.compaction.arm(
                                                active_session_id.as_deref().unwrap_or_default(),
                                                reason,
                                            );
                                            // A pending fallback abort rode this
                                            // start frame onto the run it
                                            // reveals (the fallback armed before
                                            // the delayed frame landed): the
                                            // carried epoch needs its own watcher,
                                            // the fallback's old epoch never
                                            // matches again.
                                            if let Some(epoch) = carried_abort {
                                                let supervisor = Arc::clone(&reader_supervisor);
                                                let resident = Arc::clone(&reader_resident);
                                                tokio::spawn(async move {
                                                    supervisor
                                                        .watch_unresolved_compaction_abort(
                                                            resident, epoch,
                                                        )
                                                        .await;
                                                });
                                            }
                                        }
                                        Some(Err(error)) => reader_supervisor.log_line(&format!(
                                            "a compaction_start carries no known reason: {error}"
                                        )),
                                        None => reader_supervisor
                                            .log_line("a compaction_start carries no reason"),
                                    },
                                    Some(SessionEventKind::CompactionEnd) => {
                                        let clear_error = {
                                            let mut journal = reader_supervisor
                                                .compaction_journal
                                                .lock()
                                                .expect("compaction journal lock");
                                            reader_resident.compaction.observe_end();
                                            active_session_id.as_deref().and_then(
                                                |active_session_id| {
                                                    // A failed clear keeps the record
                                                    // pending (write-before-forget, so
                                                    // memory and disk agree) — surfaced
                                                    // here so the settled run's stale
                                                    // record is visible, and retried by
                                                    // the next forwarded end.
                                                    journal.clear(active_session_id).err()
                                                },
                                            )
                                        };
                                        if let Some(error) = clear_error {
                                            reader_supervisor.log_line(&format!(
                                            "terminal compaction journal clear failed for {active_session_id:?}: {error:#}"
                                        ));
                                        }
                                    }
                                    // A new run in this worker: a turn its
                                    // reopen ended at the cap no longer holds
                                    // back the next give-up.
                                    Some(SessionEventKind::AgentStart) => reader_supervisor
                                        .interrupted_runs
                                        .run_started(&reader_resident.worker_id),
                                    Some(SessionEventKind::Other) | None => {}
                                }
                            }
                            // The send-time delivery pass (TS handleWorkerFrame
                            // parity): the session's attached connections get
                            // the worker's own bytes through the subscriber
                            // registry, other connections never wake. A session
                            // event without an active session id is dropped -
                            // TS's `!activeSessionId` guard in the same handler,
                            // not broadcast to every client.
                            if let Some(active_session_id) = active_session_id {
                                reader_supervisor.publish_session_line(
                                    &active_session_id,
                                    &super::subscribers::event_line(frame.payload),
                                );
                            }
                        }
                        Some(OutboundType::SideQuestionEvent) => {
                            let Ok(SessionAddress { active_session_id }) =
                                serde_json::from_slice(&frame.payload)
                            else {
                                continue;
                            };
                            if let Some(active_session_id) = active_session_id.map(Cow::into_owned)
                            {
                                reader_supervisor.publish_session_line(
                                    &active_session_id,
                                    &super::subscribers::event_line(frame.payload),
                                );
                            }
                        }
                        Some(OutboundType::EditorPermission) => {
                            // Only the session's editors (the connections that
                            // attached with the `editor_permission` capability)
                            // get the question.
                            let Ok(SessionAddress { active_session_id }) =
                                serde_json::from_slice(&frame.payload)
                            else {
                                continue;
                            };
                            if let Some(active_session_id) = active_session_id.map(Cow::into_owned)
                            {
                                reader_supervisor.editor_subscribers.publish(
                                    &active_session_id,
                                    &super::subscribers::event_line(frame.payload),
                                );
                            }
                        }
                        Some(OutboundType::StateTreeUpdate) => {
                            // Only the connections that subscribed to the
                            // session's state tree get the worker's bytes.
                            let Ok(SessionAddress { active_session_id }) =
                                serde_json::from_slice(&frame.payload)
                            else {
                                continue;
                            };
                            if let Some(active_session_id) = active_session_id.map(Cow::into_owned)
                            {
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
                            let Ok(payload) = serde_json::from_slice::<Value>(&frame.payload)
                            else {
                                continue;
                            };
                            // The worker's own catalog changed: its last-good
                            // snapshot can no longer be trusted as fresh (TS
                            // `heartbeatSnapshotStale = true` + a queued re-read
                            // for an in-flight pass; Rust bumps the generation,
                            // so an in-flight read keeps an older generation
                            // and can never publish itself as fresh over this
                            // invalidation), and every client re-reads the
                            // catalog (TS `broadcastHeartbeatsChanged`
                            // re-broadcast: the TS site writes the frame to
                            // each client in its set, so a session-scoped
                            // catalog view refreshes on the same push).
                            reader_resident
                                .heartbeat_snapshot_generation
                                .fetch_add(1, Ordering::Relaxed);
                            let _ = events
                                .send((ClientRouting::Broadcast, std::sync::Arc::new(payload)));
                        }
                        Some(OutboundType::CronChanged) => {
                            // A job write on the worker: its cached `cron_list`
                            // slice is stale (the frame precedes the mutating
                            // command's response on the ordered stream, so the
                            // next list after that response consults the
                            // worker again).
                            reader_resident
                                .cron_snapshot_generation
                                .fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                // The connection is gone: no reply can arrive on it any
                // more (TS `notifyClosed` -> `rejectAll`); each waiting
                // route fails with the dropped-request error. A stale
                // reader drops nothing - the newer connection's handshake
                // inserts only after its epoch bump.
                {
                    let mut pending = reader_resident.pending.lock().await;
                    if reader_resident.connection_is_current(connection_epoch) {
                        pending.clear();
                    }
                }
                reader_resident.note_connection_lost(connection_epoch);
                // The connection ended (EOF or frame error): a run without
                // an abort request dies with the worker and rides the
                // normal recovery flow; an abort-requested run is declared
                // terminal immediately — the worker can never land its own
                // end now, and the record must be durable before the
                // relaunch replays the create. A stale reader (a newer
                // connection already installed its own epoch) touches
                // nothing.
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
        // The handshake owns the channel privately (TS `pendingClient`):
        // the channel is NOT installed for routing until the auth answer
        // proves the connection — the worker answers any command other
        // than `worker_auth` as the unauthenticated FIRST command with the
        // authentication refusal and closes the connection, so a route
        // that wins the enqueue race against the handshake (the
        // registration path's roster refresh under a concurrent-launch
        // storm) would kill the connection and strand the handshake for
        // the whole connect budget — a fully-healthy worker failing its
        // launch "did not come up in time". A pre-auth route finds no
        // installed channel (`route_command` fails fast with the
        // retryable not-connected error) and the callers that tolerate it
        // (the roster refresh) skip; the install below is the
        // `worker.client = client` boundary, epoch-guarded against a
        // superseded connect installing over a live one. A failed or
        // cancelled authentication drops `pumps`, which closes both
        // socket halves.
        let auth_tx = cmd_tx.clone();

        // Authenticate against the worker within the remaining connect
        // budget (TS `handshakeBudgetMs`: probes, connect, and auth share one
        // deadline).
        // A worker whose probes ate the whole connect budget still proved
        // it is alive (the socket answered), so a launch handshake always
        // gets at least the auth floor — the floor, never the budget's
        // crumbs, and a fully-spent budget included. The launch's failure
        // mode stays the connect-budget error instead of a misleading route
        // timeout on a worker that just came up. A stop's connect has no
        // floor: it never outlives its own deadline.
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
                        format!("session worker {} did not come up in time", resident.worker_id)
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
        // The handshake answered: install the channel for routing (TS
        // `worker.client = client`, after `authenticateWorker`). A
        // superseded connect (a replacement already owns a newer
        // connection) never installs over it.
        resident
            .install_command_channel(connection_epoch, cmd_tx)
            .await;
        // A supervised connection (a stop's own connect is not one) is
        // probed for as long as it lives: a worker that stops answering is
        // killed and restarted.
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

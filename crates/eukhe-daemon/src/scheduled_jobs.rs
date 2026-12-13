//! The scheduling surface (protocol breadth wave b10): the worker arms for
//! the cron/heartbeat catalog (`cron_list`, `heartbeats_list`,
//! `heartbeat_manage`, `cron_add`, `cron_cancel`, `heartbeat_get`,
//! `heartbeat_set`, `heartbeat_update` — TS daemon-mode cases over
//! `AgentCronJobStore`), the per-session artifact store they read, and the
//! scheduler that fires due jobs into the session (TS
//! `AgentCronScheduler` + `runCronJob`).
//!
//! Store: one `AgentCronJobStore::for_session_artifacts()` per worker
//! process, like TS daemon-mode (`options.worker ?
//! AgentCronJobStore.forSessionArtifacts() : ...`); sessions register
//! their artifact partition when they bind (create and every
//! replacement flow) and jobs rebind with them. A durable session's
//! "session file" is its storage directory.
//!
//! Delivery: a due job is claimed by the store and fired as an input
//! submission on the main conversation — heartbeats on their delivery-mode
//! lane (steer / follow-up) preceded by the `heartbeat_prompt` custom row
//! (TS `promptHeartbeat` / `createHeartbeatPromptMessage`), plain cron jobs
//! as a follow-up prompt (TS queues a busy session's scheduled prompt as a
//! follow-up). The submission's request id is `<kind>:<job id>:<run
//! count>`: a fire repeated after a crash dedupes onto the admitted one
//! instead of running twice.
//! A fire is repeated when the store had not yet recorded its run: a
//! recovery that clears the claim of a dead process (or of this process's
//! unwound pass) fires an active one-shot again under its original id (it
//! stays active, due at its claim's occurrence, its run count kept), so a
//! one-shot claimed but never run still runs once, and one whose fire was
//! admitted runs once too. Kill points (kind `fire`): `intended` once the
//! claim is on record, `started` just before the fire is admitted,
//! `finished` once its result is on record. A later heartbeat fire
//! withdraws the still-queued earlier one (the TS `heartbeat:<id>` queue
//! key). The fire settles when its submission settles, so the store's run
//! bookkeeping (`lastRunAt`/`runCount`) keeps the TS record-after-run
//! timing.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::Context as _;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::types::WhenBusy;
use eukhe_durable::types::SubmissionStatus;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::platform::kill_point::kill_point;
use serde_json::{json, Value};

use eukhe_core::cron::rlm_heartbeat::{KernelCronBinding, KernelCronWiring};
use eukhe_core::cron::scheduler::{AgentCronScheduler, AgentCronSchedulerHooks};
use eukhe_core::cron::store::{
    AgentCronJobStore, CancelJobsFilter, CreateAgentCronJobInput, HeartbeatManagementAction,
    SessionBinding,
};
use eukhe_core::cron::{
    is_heartbeat_cron_job, normalize_heartbeat_delivery_mode, should_defer_heartbeat_cron_job,
    AgentCronJob, DeliveryMode, HeartbeatSessionActivity, JobSource, JobStatus,
};
use eukhe_types::heartbeat_command::normalize_heartbeat_schedule;

use crate::agent_message_ingest::{any_queued, withdraw_queued};
use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::worker::durable_host::{meta, session_exists, storage_for_path};
use crate::worker::{submit_input, InputRequest, SessionCore, SessionSlot, Worker};

/// How long a scheduler fire waits for its submission to settle before
/// answering the scheduler with a skip (a stuck turn must not pin the
/// dispatch lane forever).
const FIRE_SETTLE_TIMEOUT_MS: u64 = 15 * 60 * 1000;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The session-artifact directory for one session (TS
/// `getSessionArtifactPathForFile`): `<sessions>/../session-artifacts/<id>`
/// for both a storage directory `<sessions>/<id>/` and a legacy
/// `<sessions>/<id>.jsonl`.
pub(crate) fn session_artifact_dir(session_file: &Path, session_id: &str) -> Option<PathBuf> {
    session_file
        .parent()?
        .parent()
        .map(|root| root.join("session-artifacts").join(session_id))
}

/// The request-id prefix of one job's fires (`heartbeat:<id>:` or
/// `cron:<id>:`).
fn fire_request_prefix(job: &AgentCronJob) -> String {
    let kind = if is_heartbeat_cron_job(job) {
        "heartbeat"
    } else {
        "cron"
    };
    format!("{kind}:{}:", job.id)
}

/// The heartbeat-management action a wire `action` names, or `None` for a
/// string outside the vocabulary. The two arms that read it differ only in
/// their default (`heartbeat_manage` resumes, `heartbeat_update` clears),
/// so each names its own.
pub(crate) fn wire_heartbeat_action(action: Option<&str>) -> Option<HeartbeatManagementAction> {
    match action {
        Some("pause") => Some(HeartbeatManagementAction::Pause),
        Some("resume") => Some(HeartbeatManagementAction::Resume),
        Some("stop") => Some(HeartbeatManagementAction::Stop),
        _ => None,
    }
}

/// Whether a job is live (active or paused) rather than finished or
/// cancelled: the cut both catalogs list by default.
pub(crate) fn job_is_live(job: &AgentCronJob) -> bool {
    matches!(job.status, JobStatus::Active | JobStatus::Paused)
}

/// One job's wire row. A job always serializes, so the fallback never runs;
/// the signature keeps the projection total.
pub(crate) fn job_wire(job: &AgentCronJob) -> Value {
    serde_json::to_value(job).unwrap_or(Value::Null)
}

/// A payload string field. The scheduling commands carry theirs as optional
/// strings, so an absent or non-string field reads as the empty string.
pub(crate) fn payload_text(payload: &Value, key: &str) -> String {
    payload
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The scheduler hooks: how a claimed job reaches this session.
pub(crate) struct QueueHooks {
    core: Arc<Mutex<SessionCore>>,
    session: SessionSlot,
    events: Arc<crate::worker::EventPump>,
    user_bash: Arc<crate::user_bash::UserBash>,
    store: Arc<AgentCronJobStore>,
}

impl QueueHooks {
    /// The session's activity snapshot (TS `shouldDeferHeartbeatCronJob`
    /// inputs): the shown conversation's run, compaction, retry, and inbox
    /// plus the bash slot.
    fn activity(&self) -> HeartbeatSessionActivity {
        let core = lock(&self.core);
        let inbox = core.view.as_ref().map_or(0, |view| view.inbox.len());
        HeartbeatSessionActivity {
            is_streaming: core.is_busy(),
            is_compacting: core.is_compacting(),
            is_retrying: core
                .view
                .as_ref()
                .is_some_and(|view| view.translator.mirror().retry.is_some()),
            is_bash_running: self.user_bash.is_running(),
            has_pending_session_work: !core.suspended.is_empty(),
            unfinished_action_count: inbox + core.suspended.len(),
        }
    }

    /// TS `isPersistedCronJobRunnable` (the persisted-job half): a
    /// persisted job may only fire at a session that still exists — its
    /// storage present, still the job's session, and (for the hosted
    /// session) not archived by a `kill`. A killed or deleted session fails
    /// the check.
    async fn persisted_target_gone(&self, job: &AgentCronJob) -> bool {
        if job.session_file.is_empty() {
            return true;
        }
        let path = Path::new(&job.session_file);
        if !session_exists(path) {
            return true;
        }
        let (session_id, dir) = storage_for_path(path);
        if session_id != job.session_id {
            return true;
        }
        let Some(hosted) = self.session.get() else {
            return false;
        };
        if hosted.storage_dir() != Some(dir.as_path()) {
            return false;
        }
        meta::read_session_meta(hosted.harness(), &BACKGROUND_CONTEXT)
            .await
            .map_or(true, |meta| meta.archived)
    }

    /// The failed-runnable cancel (TS
    /// `cancelScheduledJobsForSessionFile`): the store cancels the dead
    /// session's whole job set by file, so the artifact never re-fires.
    fn cancel_jobs_for_dead_target(&self, job: &AgentCronJob) -> anyhow::Result<()> {
        self.store.cancel_jobs_for_session(
            &CancelJobsFilter {
                active_session_id: None,
                session_id: None,
                session_file: Some(job.session_file.clone()),
            },
            crate::util::now_ms(),
        )?;
        Ok(())
    }

    /// `removeQueuedHeartbeatFollowUp` (TS daemon-mode): withdraw the
    /// still-queued fires of a heartbeat job (its prompt and row).
    async fn remove_queued_heartbeat_follow_up(&self, job: &AgentCronJob) {
        if !is_heartbeat_cron_job(job) {
            return;
        }
        let Some(hosted) = self.session.get() else {
            return;
        };
        let prefix = fire_request_prefix(job);
        let withdrawn = match hosted.main() {
            Ok(main) => {
                withdraw_queued(hosted.harness(), &main, |request_id| {
                    request_id.starts_with(&prefix)
                })
                .await
            }
            Err(error) => Err(error.into()),
        };
        if let Err(error) = withdrawn {
            eprintln!("eukhe-daemon worker: withdrawing a queued heartbeat failed: {error:#}");
        }
    }

    /// Whether a fire of `job` still waits in the session's inbox.
    async fn has_queued_fire(&self, job: &AgentCronJob) -> anyhow::Result<bool> {
        let Some(hosted) = self.session.get() else {
            return Ok(false);
        };
        let prefix = fire_request_prefix(job);
        any_queued(hosted.harness(), &hosted.main()?, |request_id| {
            request_id.starts_with(&prefix)
        })
        .await
    }

    /// The fire's input: a heartbeat's `heartbeat_prompt` row and lane, or
    /// a plain cron job's or a quota wake's follow-up prompt.
    fn fire_request(job: &AgentCronJob) -> InputRequest {
        let request_id = Some(format!("{}{}", fire_request_prefix(job), job.run_count));
        let plain = |origin| InputRequest {
            text: job.prompt.clone(),
            images: Vec::new(),
            custom_row: None,
            when_busy: WhenBusy::FollowUp,
            request_id: request_id.clone(),
            origin,
        };
        match job.source {
            JobSource::Cron => return plain(InputOrigin::User),
            JobSource::QuotaResume => return plain(InputOrigin::QuotaResume),
            JobSource::Heartbeat | JobSource::RlmHeartbeat => {}
        }
        // TS `runCronJob`: a heartbeat fire delivers through
        // `promptHeartbeat`, so the turn carries the `heartbeat_prompt`
        // custom row (TS `createHeartbeatPromptMessage`) the transcript
        // renders as the heartbeat component.
        let row = eukhe_core::durable::messages::create_heartbeat_prompt_message(
            job,
            crate::util::now_ms(),
        );
        InputRequest {
            text: row.content.text(),
            images: Vec::new(),
            custom_row: Some(crate::session_custom::custom_row_value(&row)),
            when_busy: if matches!(job.delivery_mode, Some(DeliveryMode::FollowUp)) {
                WhenBusy::FollowUp
            } else {
                WhenBusy::Steer
            },
            request_id,
            origin: InputOrigin::Report {
                report: eukhe_core::durable::messages::heartbeat_report(job),
            },
        }
    }
}

impl AgentCronSchedulerHooks for QueueHooks {
    async fn run_job(&self, job: &AgentCronJob) -> anyhow::Result<Option<&'static str>> {
        // TS `runCronJob` -> `getOrCreateCronJobSession` ->
        // `isPersistedCronJobRunnable`: a persisted job whose target is no
        // longer live (killed or deleted) cancels the session's jobs and
        // skips, so a fire can never revive a stopped session.
        if self.persisted_target_gone(job).await {
            self.cancel_jobs_for_dead_target(job)?;
            return Ok(Some("skipped"));
        }
        let activity = self.activity();
        if should_defer_heartbeat_cron_job(job, &activity) {
            return Ok(Some("skipped"));
        }
        // A follow-up heartbeat due while a turn streams queues behind the
        // turn and is delivered when it ends, like any follow-up prompt. Its
        // fire is a run once queued, as a prompt queued while streaming
        // resolves once queued: the scheduler never waits out the turn.
        let queued_behind_turn = is_heartbeat_cron_job(job)
            && job.delivery_mode == Some(DeliveryMode::FollowUp)
            && activity.is_streaming;
        {
            let core = lock(&self.core);
            if !core.created || core.shutdown_requested || job.status != JobStatus::Active {
                return Ok(Some("skipped"));
            }
        }
        let Some(hosted) = self.session.get() else {
            return Ok(Some("skipped"));
        };
        // A fire is a run start: it passes the run gate (it waits while an
        // idle shutdown decides) before it resumes or admits anything.
        let admission = crate::worker::RunAdmission::enter(&self.core).await;
        // TS cron fires resume the suspension before admission
        // (`promptHeartbeat`/`promptUntilAccepted` carry `resumeIfIdle:
        // true`): a fire on a post-abort session is a resume site.
        crate::worker::resubmit_suspended(&hosted, &self.core, &self.events).await?;
        if queued_behind_turn {
            // At most one queued fire per job: a fire still waiting stands
            // for this one, which delivers nothing of its own (a skip).
            if self.has_queued_fire(job).await? {
                return Ok(Some("skipped"));
            }
        } else {
            // The TS `heartbeat:<id>` queue key: a later fire replaces the
            // queued one instead of stacking.
            self.remove_queued_heartbeat_follow_up(job).await;
        }
        // A fire into an idle session is a scheduled run: its limits fill
        // fresh. A fire that joins a running run (a steering heartbeat)
        // and a quota wake (it resumes the run it paused) start none.
        if job.source != JobSource::QuotaResume && !activity.is_streaming {
            let gate = hosted.session()?.budget();
            tokio::task::spawn_blocking(move || {
                gate.start_run(eukhe_core::durable::budget::RunStart {
                    kind: eukhe_types::budget::RunKind::Scheduled,
                    ..eukhe_core::durable::budget::RunStart::default()
                })
            })
            .await
            .context("the budget ledger call did not finish")??;
        }
        let request = Self::fire_request(job);
        kill_point("fire", "started");
        let handle =
            submit_input(&hosted.main()?, &request, &admission, &BACKGROUND_CONTEXT).await?;
        drop(admission);
        if queued_behind_turn {
            return Ok(None);
        }
        match tokio::time::timeout(
            std::time::Duration::from_millis(FIRE_SETTLE_TIMEOUT_MS),
            handle.wait(&BACKGROUND_CONTEXT),
        )
        .await
        {
            // An answered fire is a run (a failed or aborted turn still
            // answered it: TS `promptHeartbeat` resolves normally); a fire
            // withdrawn before delivery (abort, a queue edit, a later fire
            // replacing it) is the TS unrunnable-at-admission skip.
            Ok(Ok(settled)) => match settled.record().state.status() {
                SubmissionStatus::Done => Ok(None),
                SubmissionStatus::Unanswered
                | SubmissionStatus::Queued
                | SubmissionStatus::Placed => Ok(Some("skipped")),
            },
            // The session closed under the wait: the admitted fire is
            // durable and runs when the session resumes.
            Ok(Err(_)) => Ok(None),
            // The settle window expired: the fire did not run.
            Err(_) => Ok(Some("skipped")),
        }
    }
}

/// The worker's schedule catalog: the shared artifact store plus the
/// scheduler (started when the first session binds).
pub(crate) struct ScheduledJobs {
    store: Arc<AgentCronJobStore>,
    hooks: Arc<QueueHooks>,
    scheduler: tokio::sync::Mutex<Option<Arc<AgentCronScheduler<QueueHooks>>>>,
}

impl ScheduledJobs {
    pub(crate) fn new(
        core: Arc<Mutex<SessionCore>>,
        session: SessionSlot,
        user_bash: Arc<crate::user_bash::UserBash>,
        events: Arc<crate::worker::EventPump>,
    ) -> Self {
        let mut store = AgentCronJobStore::for_session_artifacts();
        // TS daemon-mode's `cronStore.onHeartbeatChange` →
        // `broadcastGlobal({ type: "heartbeats_changed" })`: any heartbeat
        // catalog change (user set/manage, agent `rlm_heartbeat` CRUD, a
        // fire's bookkeeping) broadcasts to the clients and the supervisor
        // re-broadcasts daemon-wide.
        let change_events = Arc::clone(&events);
        store.on_heartbeat_change(Box::new(move || {
            change_events.send(crate::worker::OutboundFrame::heartbeats_changed());
        }));
        // Any job write (a cron add/cancel, a fire's bookkeeping, the
        // agent's own cron tool) makes the supervisor's cached `cron_list`
        // slice of this worker stale.
        let job_events = Arc::clone(&events);
        store.on_job_change(Box::new(move || {
            job_events.send(crate::worker::OutboundFrame::cron_changed());
        }));
        let store = Arc::new(store);
        ScheduledJobs {
            hooks: Arc::new(QueueHooks {
                core,
                session,
                events,
                user_bash,
                store: Arc::clone(&store),
            }),
            store,
            scheduler: tokio::sync::Mutex::new(None),
        }
    }

    pub(crate) fn store(&self) -> &Arc<AgentCronJobStore> {
        &self.store
    }

    /// Bind the live session (TS `rebindCronJobsToState`): register the
    /// session's artifact partition, move its stored jobs onto the live
    /// ids (a heartbeat the move stops withdraws its queued fire), and
    /// start (or wake) the scheduler.
    ///
    /// # Errors
    ///
    /// Returns an error when the artifact directory cannot be created or
    /// the job rebind cannot take the cron state lock or write the state.
    pub(crate) async fn bind_session(
        &self,
        binding: SessionBinding,
        artifact_dir: Option<PathBuf>,
    ) -> anyhow::Result<()> {
        if let Some(dir) = artifact_dir {
            std::fs::create_dir_all(&dir)
                .with_context(|| format!("creating the session artifact dir {}", dir.display()))?;
            self.store
                .register_session_artifact(&binding.session_id, &dir);
        }
        if !binding.session_file.is_empty() {
            let changed = self
                .store
                .rebind_session_jobs(&binding, crate::util::now_ms())?;
            for job in changed.iter().filter(|job| {
                job.source == JobSource::Heartbeat && job.status == JobStatus::Cancelled
            }) {
                self.remove_queued_heartbeat_follow_up(job).await;
            }
        }
        let mut guard = self.scheduler.lock().await;
        if let Some(scheduler) = guard.as_ref() {
            scheduler.wake().await;
            return Ok(());
        }
        let scheduler = Arc::new(AgentCronScheduler::new(
            Arc::clone(&self.store),
            Arc::clone(&self.hooks),
        ));
        scheduler.start().await;
        *guard = Some(scheduler);
        Ok(())
    }

    /// Re-arm the timer after a catalog mutation (TS `cronScheduler.wake`).
    pub(crate) async fn wake(&self) {
        let guard = self.scheduler.lock().await;
        if let Some(scheduler) = guard.as_ref() {
            scheduler.wake().await;
        }
    }

    /// The kernel rlm heartbeat mutation hook (TS daemon-mode's
    /// controller post-mutation work: `removeQueuedHeartbeatFollowUp`
    /// where the mutation withdraws the queued fire, then
    /// `cronScheduler.wake()`): carried by the session's kernel cron
    /// wiring, invoked by the `rlm_heartbeat.*` host handlers after every
    /// create/update/delete. Without the wake the bind-time arm — taken
    /// over an empty store — leaves no timer, and a heartbeat created
    /// afterwards never fires.
    pub(crate) fn mutation_hook(
        self: &Arc<Self>,
    ) -> eukhe_core::cron::rlm_heartbeat::RlmHeartbeatMutationHook {
        let scheduled = Arc::clone(self);
        Arc::new(move |mutation| {
            let scheduled = Arc::clone(&scheduled);
            Box::pin(async move {
                if mutation.drop_queued {
                    scheduled
                        .remove_queued_heartbeat_follow_up(&mutation.job)
                        .await;
                }
                scheduled.wake().await;
            })
        })
    }

    /// `removeQueuedHeartbeatFollowUp` (TS daemon-mode): withdraw the
    /// queued fire of a heartbeat job from the session's inbox.
    pub(crate) async fn remove_queued_heartbeat_follow_up(&self, job: &AgentCronJob) {
        self.hooks.remove_queued_heartbeat_follow_up(job).await;
    }
}

/// The bind inputs of one live session (TS `SessionBinding` plus the
/// session's artifact partition): `None` for in-memory sessions.
pub(crate) fn live_binding(core: &SessionCore) -> Option<(SessionBinding, Option<PathBuf>)> {
    let dir = core.session_dir.as_ref()?;
    Some((
        SessionBinding {
            active_session_id: core.active_session_id.clone(),
            session_id: core.session_id.clone(),
            session_file: dir.to_string_lossy().into_owned(),
            cwd: core.cwd.clone(),
        },
        session_artifact_dir(dir, &core.session_id),
    ))
}

impl Worker {
    /// The kernel cron wiring of a session this worker opens (TS
    /// daemon-mode wires its `AgentCronJobStore.forSessionArtifacts()` into
    /// the session runtime): the shared store, the live/durable identity
    /// kernel-created heartbeats bind to, and the mutation hook.
    pub(crate) fn kernel_cron_wiring(
        &self,
        session_id: &str,
        storage_dir: Option<&Path>,
        cwd: &str,
    ) -> KernelCronWiring {
        let active_session_id = lock(&self.core).active_session_id.clone();
        KernelCronWiring {
            store: Arc::clone(self.scheduled.store()),
            binding: Some(KernelCronBinding {
                active_session_id,
                session_id: session_id.to_owned(),
                session_file: storage_dir.map_or_default(|dir| dir.to_string_lossy().into_owned()),
                cwd: cwd.to_owned(),
            }),
            mutation_hook: Some(self.scheduled.mutation_hook()),
        }
    }

    /// Register the live session's artifact partition on the store
    /// (idempotent) so catalog reads see this session's jobs.
    fn bind_store_artifact(&self, core: &SessionCore) {
        let Some(dir) = core.session_dir.as_ref() else {
            return;
        };
        if let Some(artifacts) = session_artifact_dir(dir, &core.session_id) {
            self.scheduled
                .store()
                .register_session_artifact(&core.session_id, &artifacts);
        }
    }

    /// The session core with this session's store partition bound: the
    /// guard every store read starts from, so a read cannot be served
    /// another session's jobs.
    fn bound_core(&self) -> std::sync::MutexGuard<'_, SessionCore> {
        let core = lock(&self.core);
        self.bind_store_artifact(&core);
        core
    }

    /// TS `cancelScheduledJobsForSession(state)` (the killed close's
    /// schedule cancel): the session's whole job set cancels (matched by
    /// any of the session's three identities, exactly the TS filter), each
    /// cancelled heartbeat's queued fire withdraws
    /// (`removeQueuedHeartbeatFollowUp`), and the scheduler re-arms. The
    /// cancel is durable, so the stopped session's own heartbeats can
    /// never revive it; a failed store write surfaces to the caller.
    pub(crate) async fn cancel_session_scheduled_jobs(&self) -> anyhow::Result<()> {
        let (active_session_id, session_id, session_file) = {
            let core = lock(&self.core);
            self.bind_store_artifact(&core);
            let Some(session_file) = core.session_file() else {
                return Ok(());
            };
            (
                core.active_session_id.clone(),
                core.session_id.clone(),
                session_file,
            )
        };
        let cancelled = self.scheduled.store().cancel_jobs_for_session(
            &CancelJobsFilter {
                active_session_id: Some(active_session_id),
                session_id: Some(session_id),
                session_file: Some(session_file),
            },
            crate::util::now_ms(),
        )?;
        for job in &cancelled {
            self.scheduled.remove_queued_heartbeat_follow_up(job).await;
        }
        if !cancelled.is_empty() {
            self.scheduled.wake().await;
        }
        Ok(())
    }

    /// TS `cancelSubagentRlmHeartbeats(state)` (the replaced close of a
    /// subagent): only the subagent's RLM heartbeat jobs cancel; the plain
    /// cron jobs survive the replacement. A top-level session cancels
    /// nothing here (the TS `kind !== "subagent"` gate). A failed store
    /// write surfaces to the caller.
    pub(crate) async fn cancel_session_rlm_heartbeats(&self) -> anyhow::Result<()> {
        let (is_subagent, active_session_id) = {
            let core = lock(&self.core);
            self.bind_store_artifact(&core);
            (
                core.runtime_kind == crate::worker::RuntimeKind::Subagent,
                core.active_session_id.clone(),
            )
        };
        if !is_subagent {
            return Ok(());
        }
        let cancelled = self
            .scheduled
            .store()
            .cancel_rlm_heartbeats_for_session(&active_session_id, crate::util::now_ms())?;
        for job in &cancelled {
            self.scheduled.remove_queued_heartbeat_follow_up(job).await;
        }
        if !cancelled.is_empty() {
            self.scheduled.wake().await;
        }
        Ok(())
    }

    /// TS `cancelScheduledJobsForSessionFile` (the saved-session delete's
    /// `afterFileRemoved` hook): register the deleted session's artifact
    /// partition (only when its store file exists) and cancel its whole
    /// job set by path, so the jobs die with the delete even if the
    /// partition removal fails. The hook runs once the storage is gone, so
    /// the partition derives from the path (`<id>/` or `<id>.jsonl`), not
    /// from a session read. Best-effort: the deletion never fails on a
    /// store error (the TS hook's failures are logged, not thrown).
    pub(crate) fn cancel_deleted_session_jobs(&self, session_file: &Path) {
        let (session_id, _) = storage_for_path(session_file);
        if session_id.is_empty() {
            return;
        }
        let Some(dir) = session_artifact_dir(session_file, &session_id) else {
            return;
        };
        if !dir
            .join(eukhe_core::cron::store::SESSION_SCHEDULED_JOBS_FILENAME)
            .is_file()
        {
            return;
        }
        self.scheduled
            .store()
            .register_session_artifact(&session_id, &dir);
        if let Err(error) = self.scheduled.store().cancel_jobs_for_session(
            &CancelJobsFilter {
                active_session_id: None,
                session_id: None,
                session_file: Some(session_file.to_string_lossy().to_string()),
            },
            crate::util::now_ms(),
        ) {
            eprintln!("failed to cancel deleted session jobs: {error}");
        }
    }
}

// The nine scheduling protocol arms (cron_list, heartbeats_list, heartbeat_manage,
// cron_add, cron_cancel, heartbeat_get, heartbeat_set, heartbeat_update) live in
// the child module (scheduled_jobs::arms) as the same inherent impl Worker block -
// every arm keeps its pub(crate) level, so the command dispatcher and the tests
// resolve them through the type, ZERO path churn.
mod arms;

// The inline unit battery lives in the child module (scheduled_jobs::tests);
// its use-super glob resolves through this facade's bindings.
#[cfg(test)]
mod tests;

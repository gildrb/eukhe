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
use crate::worker::durable_host::{meta, session_exists, storage_for_path};
use crate::worker::{submit_input, InputRequest, SessionCore, SessionSlot, Worker};

const FIRE_SETTLE_TIMEOUT_MS: u64 = 15 * 60 * 1000;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn session_artifact_dir(session_file: &Path, session_id: &str) -> Option<PathBuf> {
  session_file
    .parent()?
    .parent()
    .map(|root| root.join("session-artifacts").join(session_id))
}

fn fire_request_prefix(job: &AgentCronJob) -> String {
  let kind = if is_heartbeat_cron_job(job) {
    "heartbeat"
  } else {
    "cron"
  };
  format!("{kind}:{}:", job.id)
}

pub(crate) fn wire_heartbeat_action(action: Option<&str>) -> Option<HeartbeatManagementAction> {
  match action {
    Some("pause") => Some(HeartbeatManagementAction::Pause),
    Some("resume") => Some(HeartbeatManagementAction::Resume),
    Some("stop") => Some(HeartbeatManagementAction::Stop),
    _ => None,
  }
}

pub(crate) fn job_is_live(job: &AgentCronJob) -> bool {
  matches!(job.status, JobStatus::Active | JobStatus::Paused)
}

pub(crate) fn job_wire(job: &AgentCronJob) -> Value {
  serde_json::to_value(job).unwrap_or(Value::Null)
}

pub(crate) struct QueueHooks {
  core: Arc<Mutex<SessionCore>>,
  session: SessionSlot,
  events: Arc<crate::worker::EventPump>,
  user_bash: Arc<crate::user_bash::UserBash>,
  store: Arc<AgentCronJobStore>,
}

impl QueueHooks {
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
    let row =
      eukhe_core::durable::messages::create_heartbeat_prompt_message(job, crate::util::now_ms());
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
    if self.persisted_target_gone(job).await {
      self.cancel_jobs_for_dead_target(job)?;
      return Ok(Some("skipped"));
    }
    let activity = self.activity();
    if should_defer_heartbeat_cron_job(job, &activity) {
      return Ok(Some("skipped"));
    }
    let queued_behind_turn = is_heartbeat_cron_job(job)
      && job.delivery_mode == Some(DeliveryMode::FollowUp)
      && activity.is_streaming;
    {
      let core = lock(&self.core);
      if !core.created || core.shutdown_requested {
        return Ok(Some("skipped"));
      }
    }
    let Some(hosted) = self.session.get() else {
      return Ok(Some("skipped"));
    };
    let admission = crate::worker::RunAdmission::enter(&self.core).await;
    crate::worker::resubmit_suspended(&hosted, &self.core, &self.events).await?;
    if queued_behind_turn {
      if self.has_queued_fire(job).await? {
        return Ok(Some("skipped"));
      }
    } else {
      self.remove_queued_heartbeat_follow_up(job).await;
    }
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
    let handle = submit_input(&hosted.main()?, &request, &admission, &BACKGROUND_CONTEXT).await?;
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
      Ok(Ok(settled)) => match settled.record().state.status() {
        SubmissionStatus::Done => Ok(None),
        SubmissionStatus::Unanswered | SubmissionStatus::Queued | SubmissionStatus::Placed => {
          Ok(Some("skipped"))
        }
      },
      Ok(Err(_)) => Ok(None),
      Err(_) => Ok(Some("skipped")),
    }
  }
}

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
    let change_events = Arc::clone(&events);
    store.on_heartbeat_change(Box::new(move || {
      change_events.send(crate::worker::OutboundFrame::heartbeats_changed());
    }));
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

  /// # Errors
  pub(crate) async fn bind_session(
    &self,
    binding: SessionBinding,
    artifact_dir: Option<PathBuf>,
  ) -> anyhow::Result<()> {
    if let Some(dir) = artifact_dir {
      std::fs::create_dir_all(&dir)
        .with_context(|| format!("creating the session artifact dir {}", dir.display()))?;
      self
        .store
        .register_session_artifact(&binding.session_id, &dir);
    }
    if !binding.session_file.is_empty() {
      let changed = self
        .store
        .rebind_session_jobs(&binding, crate::util::now_ms())?;
      for job in changed
        .iter()
        .filter(|job| job.source == JobSource::Heartbeat && job.status == JobStatus::Cancelled)
      {
        self.hooks.remove_queued_heartbeat_follow_up(job).await;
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

  pub(crate) async fn wake(&self) {
    let guard = self.scheduler.lock().await;
    if let Some(scheduler) = guard.as_ref() {
      scheduler.wake().await;
    }
  }

  pub(crate) fn mutation_hook(
    self: &Arc<Self>,
  ) -> eukhe_core::cron::rlm_heartbeat::RlmHeartbeatMutationHook {
    let scheduled = Arc::clone(self);
    Arc::new(move |mutation| {
      let scheduled = Arc::clone(&scheduled);
      Box::pin(async move {
        let withdraw = mutation.drop_queued.then_some(&mutation.job);
        scheduled.rearm(withdraw).await;
      })
    })
  }

  async fn rearm(&self, withdraw: Option<&AgentCronJob>) {
    if let Some(job) = withdraw {
      self.hooks.remove_queued_heartbeat_follow_up(job).await;
    }
    self.wake().await;
  }

  async fn finish_cancellation(&self, cancelled: &[AgentCronJob]) {
    for job in cancelled {
      self.hooks.remove_queued_heartbeat_follow_up(job).await;
    }
    if !cancelled.is_empty() {
      self.wake().await;
    }
  }
}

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

  fn bind_store_artifact(&self, core: &SessionCore) {
    let Some(dir) = core.session_dir.as_ref() else {
      return;
    };
    if let Some(artifacts) = session_artifact_dir(dir, &core.session_id) {
      self
        .scheduled
        .store()
        .register_session_artifact(&core.session_id, &artifacts);
    }
  }

  fn bound_core(&self) -> std::sync::MutexGuard<'_, SessionCore> {
    let core = lock(&self.core);
    self.bind_store_artifact(&core);
    core
  }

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
    self.scheduled.finish_cancellation(&cancelled).await;
    Ok(())
  }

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
    self.scheduled.finish_cancellation(&cancelled).await;
    Ok(())
  }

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
    self
      .scheduled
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

mod arms;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eukhe_core::execution::rlm::{kernel_background_jobs, release_settled_kernel};
use eukhe_core::resources::settings::{IdleEviction, SettingsManager};
use serde_json::json;
use tokio::sync::Notify;

use super::{SessionCore, SessionSlot};
use crate::hosting::user_bash::UserBash;
use crate::scheduling::scheduled_jobs::ScheduledJobs;
use crate::session_input_pause::InputPauseTable;
use crate::supervisor_link::SupervisorLink;

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  mutex
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) struct ParkContext {
  pub(crate) core: Arc<std::sync::Mutex<SessionCore>>,
  pub(crate) session: SessionSlot,
  pub(crate) user_bash: Arc<UserBash>,
  pub(crate) input_pauses: InputPauseTable,
  pub(crate) scheduled: Arc<ScheduledJobs>,
  pub(crate) link: Arc<SupervisorLink>,
  pub(crate) worker_token: String,
  pub(crate) agent_dir: PathBuf,
  pub(crate) park_notify: Arc<Notify>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ParkGates {
  pub(crate) attached: bool,
  pub(crate) compacting: bool,
  pub(crate) shutdown: bool,
  pub(crate) busy: bool,
  pub(crate) queued: bool,
  pub(crate) paused: bool,
  pub(crate) bash: bool,
  pub(crate) child: bool,
}

impl ParkGates {
  pub(crate) fn of(core: &SessionCore, paused: bool, bash: bool) -> Self {
    Self {
      attached: !core.attached_client_ids.is_empty(),
      compacting: core.is_compacting(),
      shutdown: core.shutdown_requested,
      busy: core.is_busy(),
      queued: super::summary::queued_inputs(core) > 0,
      paused,
      bash,
      child: core.rlm_depth > 0,
    }
  }

  fn parked_for(self, run: RunPark) -> bool {
    !self.attached
      && !self.compacting
      && !self.shutdown
      && !self.paused
      && (run == RunPark::Held || (!self.busy && !self.queued))
      && !self.bash
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunPark {
  Free,
  Held,
}

pub(crate) fn child_release_due(gates: ParkGates, run: RunPark) -> bool {
  gates.child && gates.parked_for(run)
}

const LEFT_SESSION_GRACE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Activity {
  pub(crate) last_ms: u64,
  pub(crate) left_ms: Option<u64>,
}

impl Activity {
  pub(crate) fn of(core: &SessionCore) -> Self {
    Self {
      last_ms: core.last_activity_ms,
      left_ms: core.left_at_ms,
    }
  }
}

const SETTLED_CHILD_GRACE: Duration = Duration::from_secs(30);

pub(crate) fn idle_window(
  gates: ParkGates,
  activity: Activity,
  now_ms: u64,
  eviction: IdleEviction,
) -> Option<Duration> {
  if !gates.parked_for(RunPark::Free) {
    return None;
  }
  let IdleEviction::Minutes(minutes) = eviction else {
    return None;
  };
  Some(remaining_idle_time(gates.child, activity, now_ms, minutes))
}

fn remaining_idle_time(child: bool, activity: Activity, now_ms: u64, minutes: u64) -> Duration {
  let idle_ms = now_ms.saturating_sub(activity.last_ms);
  let threshold_ms = minutes.saturating_mul(60_000);
  let mut remaining = Duration::from_millis(threshold_ms.saturating_sub(idle_ms));
  if child {
    remaining = remaining.min(SETTLED_CHILD_GRACE.saturating_sub(Duration::from_millis(idle_ms)));
  }
  match activity.left_ms {
    Some(left_ms) => {
      let since = now_ms.saturating_sub(left_ms.max(activity.last_ms));
      remaining.min(LEFT_SESSION_GRACE.saturating_sub(Duration::from_millis(since)))
    }
    None => remaining,
  }
}

fn has_registered_job(scheduled: &ScheduledJobs, active_session_id: &str) -> bool {
  scheduled.store().list().iter().any(|job| {
    job.active_session_id == active_session_id
      && matches!(
        job.status,
        eukhe_core::orchestration::cron::JobStatus::Active
          | eukhe_core::orchestration::cron::JobStatus::Paused
      )
  })
}

pub(crate) async fn passivation_loop(context: ParkContext) {
  context.park_notify.notified().await;
  loop {
    let (gates, activity, cwd, active_session_id) = {
      let core = lock(&context.core);
      (
        ParkGates::of(
          &core,
          context.input_pauses.paused(),
          context.user_bash.is_running(),
        ),
        Activity::of(&core),
        core.cwd.clone(),
        core.active_session_id.clone(),
      )
    };
    release_settled_child_kernel(&context, gates, &active_session_id).await;
    let eviction =
      SettingsManager::create(std::path::Path::new(&cwd), &context.agent_dir).get_idle_eviction();
    let Some(remaining) = idle_window(gates, activity, crate::util::now_ms(), eviction) else {
      context.park_notify.notified().await;
      continue;
    };
    tokio::select! {
        () = context.park_notify.notified() => {}
        () = tokio::time::sleep(remaining) => {
            maybe_request_idle_passivation(&context, cwd.clone()).await;
            tokio::select! {
                () = context.park_notify.notified() => {}
                () = tokio::time::sleep(IDLE_RETRY_PAUSE) => {}
            }
        }
    }
  }
}

const IDLE_RETRY_PAUSE: Duration = Duration::from_secs(30);

async fn release_settled_child_kernel(
  context: &ParkContext,
  gates: ParkGates,
  active_session_id: &str,
) {
  let Some(hosted) = context.session.get() else {
    return;
  };
  let Ok(main) = hosted.main() else {
    return;
  };
  let run = if hosted.deps().run_pause.view().held {
    RunPark::Held
  } else {
    RunPark::Free
  };
  if !child_release_due(gates, run) || has_registered_job(&context.scheduled, active_session_id) {
    return;
  }
  let working = match run {
    RunPark::Free => {
      super::run_gate::background_work(&context.session, &context.user_bash).await
        == crate::hosting::work_gate::Work::Ongoing
    }
    RunPark::Held => {
      context.user_bash.is_running() || kernel_background_jobs(hosted.deps(), main.id()) > 0
    }
  };
  if working {
    return;
  }
  release_settled_kernel(hosted.deps(), main.id()).await;
}

async fn maybe_request_idle_passivation(context: &ParkContext, cwd: String) {
  let (gates, activity, active_session_id) = {
    let core = lock(&context.core);
    (
      ParkGates::of(
        &core,
        context.input_pauses.paused(),
        context.user_bash.is_running(),
      ),
      Activity::of(&core),
      core.active_session_id.clone(),
    )
  };
  if !gates.parked_for(RunPark::Free) || has_registered_job(&context.scheduled, &active_session_id)
  {
    return;
  }
  if super::run_gate::background_work(&context.session, &context.user_bash).await
    == crate::hosting::work_gate::Work::Ongoing
  {
    return;
  }
  let settings = SettingsManager::create(std::path::Path::new(&cwd), &context.agent_dir);
  let eviction = settings.get_idle_eviction();
  let IdleEviction::Minutes(minutes) = eviction else {
    return;
  };
  if !remaining_idle_time(gates.child, activity, crate::util::now_ms(), minutes).is_zero() {
    context.park_notify.notify_one();
    return;
  }
  let command = json!({
      "type": "worker_idle_passivation",
      "workerToken": context.worker_token,
      "idleMinutes": minutes,
  });
  let _ = context.link.request(command, Duration::from_secs(30)).await;
}

#[cfg(test)]
#[path = "passivation_tests.rs"]
mod tests;

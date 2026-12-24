use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eukhe_core::durable::rlm::{kernel_background_jobs, release_settled_kernel};
use eukhe_core::settings::{IdleEviction, SettingsManager};
use serde_json::json;
use tokio::sync::Notify;

use super::{SessionCore, SessionSlot};
use crate::scheduled_jobs::ScheduledJobs;
use crate::session_input_pause::InputPauseTable;
use crate::supervisor_link::SupervisorLink;
use crate::user_bash::UserBash;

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
        eukhe_core::cron::JobStatus::Active | eukhe_core::cron::JobStatus::Paused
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
        == crate::work_gate::Work::Ongoing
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
    == crate::work_gate::Work::Ongoing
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
mod tests {
  use super::*;

  fn core(attached: usize, rlm_depth: u32) -> std::sync::Mutex<SessionCore> {
    let mut core = SessionCore::test_core("/tmp".to_string());
    core.attached_client_ids = vec!["client".to_string(); attached];
    core.rlm_depth = rlm_depth;
    core.last_activity_ms = 10_000;
    std::sync::Mutex::new(core)
  }

  fn gates(attached: usize, rlm_depth: u32, paused: bool, bash: bool) -> ParkGates {
    let core = core(attached, rlm_depth);
    let guard = crate::worker::lock_core(&core);
    ParkGates::of(&guard, paused, bash)
  }

  #[test]
  fn the_child_release_needs_the_park_state() {
    assert!(child_release_due(gates(0, 1, false, false), RunPark::Free));
    assert!(
      !child_release_due(gates(0, 0, false, false), RunPark::Free),
      "a root never releases"
    );
    assert!(
      !child_release_due(gates(1, 1, false, false), RunPark::Free),
      "an attached client holds it"
    );
    assert!(
      !child_release_due(gates(0, 1, true, false), RunPark::Free),
      "a pause defers it"
    );
    assert!(
      !child_release_due(gates(0, 1, false, true), RunPark::Free),
      "a live bash holds it"
    );
  }

  #[test]
  fn a_live_park_never_releases() {
    let core = core(0, 1);
    {
      let mut locked = crate::worker::lock_core(&core);
      locked.shutdown_requested = true;
    }
    let gates = ParkGates::of(&crate::worker::lock_core(&core), false, false);
    assert!(!child_release_due(gates, RunPark::Free));
    assert!(!child_release_due(gates, RunPark::Held));
  }

  #[test]
  fn a_held_paused_run_counts_as_idle_for_the_release() {
    let paused_worker = ParkGates {
      busy: true,
      queued: true,
      ..gates(0, 1, false, false)
    };
    assert_eq!(
      (
        child_release_due(paused_worker, RunPark::Held),
        child_release_due(paused_worker, RunPark::Free),
        child_release_due(
          ParkGates {
            attached: true,
            ..paused_worker
          },
          RunPark::Held
        ),
        child_release_due(
          ParkGates {
            bash: true,
            ..paused_worker
          },
          RunPark::Held
        ),
      ),
      (true, false, false, false)
    );
  }

  #[test]
  fn the_idle_window_arms_for_a_parked_session() {
    let parked = gates(0, 0, false, false);
    let active = |last_ms| Activity {
      last_ms,
      left_ms: None,
    };
    assert_eq!(
      idle_window(
        parked,
        active(10_000),
        10_000 + 60_000,
        IdleEviction::Minutes(5)
      ),
      Some(Duration::from_mins(4)),
      "four minutes remain of the five"
    );
    assert_eq!(
      idle_window(parked, active(10_000), 10_000 + 60_000, IdleEviction::Off),
      None,
      "an off threshold never arms"
    );
    assert_eq!(
      idle_window(parked, active(10_000), 10_000, IdleEviction::Minutes(5)),
      Some(Duration::from_mins(5)),
      "a fresh park arms the whole window"
    );
    assert_eq!(
      idle_window(
        gates(0, 1, false, false),
        active(10_000),
        10_000,
        IdleEviction::Minutes(5)
      ),
      Some(SETTLED_CHILD_GRACE)
    );
    assert_eq!(
      idle_window(
        gates(0, 1, false, false),
        active(10_000),
        10_000 + 30_000,
        IdleEviction::Minutes(5)
      ),
      Some(Duration::ZERO)
    );
    assert_eq!(
      idle_window(
        gates(0, 0, true, false),
        active(0),
        0,
        IdleEviction::Minutes(5)
      ),
      None
    );
    assert_eq!(
      idle_window(
        gates(1, 0, false, false),
        active(0),
        0,
        IdleEviction::Minutes(5)
      ),
      None
    );
  }

  #[test]
  fn a_left_session_waits_only_the_left_grace() {
    let parked = gates(0, 0, false, false);
    let left = |last_ms, left_ms| Activity {
      last_ms,
      left_ms: Some(left_ms),
    };
    let window =
      |gates, activity, now_ms| idle_window(gates, activity, now_ms, IdleEviction::Minutes(90));
    assert_eq!(
      (
        window(parked, left(1_000, 5_000), 5_000),
        window(parked, left(1_000, 5_000), 15_000),
        window(parked, left(1_000, 5_000), 60_000),
        window(parked, left(20_000, 5_000), 30_000),
        window(
          ParkGates {
            busy: true,
            ..parked
          },
          left(1_000, 5_000),
          60_000
        ),
        window(gates(0, 1, false, false), left(1_000, 5_000), 60_000),
        idle_window(parked, left(1_000, 5_000), 60_000, IdleEviction::Off),
      ),
      (
        Some(LEFT_SESSION_GRACE),
        Some(Duration::from_secs(20)),
        Some(Duration::ZERO),
        Some(Duration::from_secs(20)),
        None,
        Some(Duration::ZERO),
        None,
      )
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn an_early_fire_re_arms_the_park() {
    use futures::FutureExt as _;
    let (dir, worker) = crate::durable_test_support::created_worker_with(
      "early-fire",
      serde_json::json!(["done"]),
      serde_json::json!({}),
    )
    .await;
    let park_notify = Arc::new(Notify::new());
    let context = ParkContext {
      core: Arc::clone(&worker.core),
      session: worker.session.clone(),
      user_bash: Arc::clone(&worker.user_bash),
      input_pauses: worker.input_pauses.clone(),
      scheduled: Arc::clone(&worker.scheduled),
      link: Arc::new(SupervisorLink::new(PathBuf::new())),
      worker_token: "token".to_owned(),
      agent_dir: dir.path().join("agent"),
      park_notify: Arc::clone(&park_notify),
    };
    let cwd = {
      let mut core = lock(&worker.core);
      core.attached_client_ids.clear();
      core.left_at_ms = Some(crate::util::now_ms());
      core.cwd.clone()
    };
    maybe_request_idle_passivation(&context, cwd).await;
    assert!(
      park_notify.notified().now_or_never().is_some(),
      "the early fire re-armed the park"
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_parked_child_keeps_its_kernel_while_a_background_job_runs() {
    const SESSION: &str = "child-background-job";
    let gate_dir = tempfile::tempdir().expect("tempdir");
    let gate = gate_dir.path().join("gate");
    let command = format!("while [ ! -f '{}' ]; do sleep 0.05; done", gate.display());
    let cell = format!("from rlm import bash\nbuild = bash({command:?})");
    let (dir, worker) = crate::durable_test_support::created_worker_with(
            SESSION,
            serde_json::json!([
                { "content": [{ "type": "toolCall", "name": "python", "arguments": { "code": cell }, "id": "call-1" }] },
                "started",
                "settled",
            ]),
            serde_json::json!({ "rlmDepth": 1 }),
        )
        .await;
    let context = ParkContext {
      core: Arc::clone(&worker.core),
      session: worker.session.clone(),
      user_bash: Arc::clone(&worker.user_bash),
      input_pauses: worker.input_pauses.clone(),
      scheduled: Arc::clone(&worker.scheduled),
      link: Arc::new(SupervisorLink::new(PathBuf::new())),
      worker_token: "token".to_owned(),
      agent_dir: dir.path().join("agent"),
      park_notify: Arc::clone(&worker.park_notify),
    };
    let park = || {
      let core = lock(&worker.core);
      let gates = ParkGates::of(&core, false, false);
      assert!(
        child_release_due(gates, RunPark::Free),
        "the child parked: {gates:?}"
      );
      gates
    };
    let jobs = || {
      let hosted = worker.session.get().expect("a hosted session");
      let main = hosted.main().expect("main conversation");
      eukhe_core::durable::rlm::kernel_background_jobs(hosted.deps(), main.id())
    };
    let idle = |payload: serde_json::Value| {
      let worker = Arc::clone(&worker);
      async move {
        let idle = worker.dispatch("wait_for_idle", &payload).await;
        assert!(idle.success, "wait_for_idle: {idle:?}");
      }
    };

    let prompt = worker
      .dispatch("prompt", &serde_json::json!({ "message": "build" }))
      .await;
    assert!(prompt.success, "prompt: {prompt:?}");
    idle(serde_json::json!({})).await;
    assert_eq!(jobs(), 1, "the build runs in the child's kernel");
    release_settled_child_kernel(&context, park(), SESSION).await;
    assert_eq!(jobs(), 1, "the park kept the kernel and its build");

    std::fs::write(&gate, "").expect("open the gate");
    idle(serde_json::json!({ "waitForRlmQuiescence": true, "waitForBackgroundJobs": true })).await;
    release_settled_child_kernel(&context, park(), SESSION).await;
    let listed = worker
      .dispatch(
        "list_kernel_bash",
        &serde_json::json!({ "activeSessionId": SESSION }),
      )
      .await;
    assert_eq!(
      listed.error.as_deref(),
      Some("Kernel is not running"),
      "the settled child released its kernel: {listed:?}"
    );
  }
}

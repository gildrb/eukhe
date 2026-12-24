use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::{Mutex, Notify};

use super::store::{
  AgentCronDispatch, AgentCronJobStore, DispatchOutcome, DispatchResultOptions, RunningDispatch,
};

const MAX_TIMEOUT_MS: u64 = 2_147_483_647;

type PendingDispatch = (RunningDispatch, Option<Box<dyn FnOnce() + Send>>);

pub trait AgentCronSchedulerHooks: Send + Sync {
  fn run_job(
    &self,
    job: &super::AgentCronJob,
  ) -> impl Future<Output = anyhow::Result<Option<&'static str>>> + Send;
  fn begin_dispatch(&self, _dispatch: &AgentCronDispatch) -> Option<Box<dyn FnOnce() + Send>> {
    None
  }
  fn now(&self) -> u64 {
    super::store::now_millis()
  }
  fn on_error(&self, _job: &super::AgentCronJob, _error: &str) {}
}

pub struct AgentCronScheduler<H: AgentCronSchedulerHooks> {
  core: Arc<SchedulerCore<H>>,
  timer: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

pub struct SchedulerCore<H: AgentCronSchedulerHooks> {
  store: Arc<AgentCronJobStore>,
  hooks: Arc<H>,
  running: AtomicBool,
  stopped: AtomicBool,
  has_started: AtomicBool,
  dispatch_lanes: Mutex<HashMap<String, Arc<Mutex<()>>>>,
  wake: Notify,
}

impl<H: AgentCronSchedulerHooks + 'static> AgentCronScheduler<H> {
  pub fn new(store: Arc<AgentCronJobStore>, hooks: Arc<H>) -> Self {
    Self {
      core: Arc::new(SchedulerCore {
        store,
        hooks,
        running: AtomicBool::new(false),
        stopped: AtomicBool::new(true),
        has_started: AtomicBool::new(false),
        dispatch_lanes: Mutex::new(HashMap::new()),
        wake: Notify::new(),
      }),
      timer: Mutex::new(None),
    }
  }

  pub async fn start(&self) {
    self.core.stopped.store(false, Ordering::SeqCst);
    if !self.core.has_started.swap(true, Ordering::SeqCst) {
      let now = self.core.hooks.now();
      if let Err(error) = self.core.store.recover_interrupted_dispatches(now) {
        tracing::warn!(%error, "cron recovery failed at start");
      }
    }
    self.schedule_next().await;
  }

  pub async fn stop(&self) {
    self.core.stopped.store(true, Ordering::SeqCst);
    if let Some(handle) = self.timer.lock().await.take() {
      handle.abort();
    }
  }

  pub async fn wake(&self) {
    if self.core.stopped.load(Ordering::SeqCst) {
      return;
    }
    self.core.wake.notify_waiters();
    self.schedule_next().await;
  }

  /// # Errors
  pub async fn run_due(&self) -> anyhow::Result<usize> {
    self.core.run_due_at(self.core.hooks.now()).await
  }
}

struct RunningGuard<'a>(&'a AtomicBool);

impl Drop for RunningGuard<'_> {
  fn drop(&mut self) {
    self.0.store(false, Ordering::SeqCst);
  }
}

impl<H: AgentCronSchedulerHooks + 'static> SchedulerCore<H> {
  /// # Errors
  pub async fn run_due_at(&self, now: u64) -> anyhow::Result<usize> {
    if (self.stopped.load(Ordering::SeqCst) && self.has_started.load(Ordering::SeqCst))
      || self
        .running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
      return Ok(0);
    }
    let _running = RunningGuard(&self.running);
    self.store.recover_interrupted_dispatches(now)?;
    let claimed = self.store.claim_due(now, self.hooks.now())?;
    let dispatches: Vec<PendingDispatch> = claimed
      .into_iter()
      .map(|running| {
        let end_dispatch = self.hooks.begin_dispatch(running.dispatch());
        (running, end_dispatch)
      })
      .collect();
    let ran = self.dispatch_all(dispatches).await;
    Ok(ran)
  }

  async fn dispatch_all(&self, dispatches: Vec<PendingDispatch>) -> usize {
    let handles = dispatches
      .into_iter()
      .map(|(dispatch, end)| self.queue_dispatch(dispatch, end));
    let results = futures::future::join_all(handles).await;
    results
      .into_iter()
      .filter(|&outcome| outcome == DispatchOutcome::Ran)
      .count()
  }

  async fn queue_dispatch(
    &self,
    running: RunningDispatch,
    end_dispatch: Option<Box<dyn FnOnce() + Send>>,
  ) -> DispatchOutcome {
    let lane_key = running.dispatch().job.active_session_id.clone();
    let lane = {
      let mut lanes = self.dispatch_lanes.lock().await;
      lanes
        .entry(lane_key.clone())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
    };
    let _guard = lane.lock().await;
    let result = self.run_dispatch(running, end_dispatch).await;
    let mut lanes = self.dispatch_lanes.lock().await;
    lanes.remove(&lane_key);
    result
  }

  async fn run_dispatch(
    &self,
    running: RunningDispatch,
    end_dispatch: Option<Box<dyn FnOnce() + Send>>,
  ) -> DispatchOutcome {
    let dispatch: &AgentCronDispatch = running.dispatch();
    let (outcome, run_error) = if let Some(job) = self.store.get_claimed_job(&dispatch.job.id) {
      match self.hooks.run_job(&job).await {
        Ok(Some("skipped")) => (DispatchOutcome::Skipped, None),
        Ok(_) => (DispatchOutcome::Ran, None),
        Err(error) => {
          let message = error.to_string();
          self.hooks.on_error(&job, &message);
          (DispatchOutcome::Ran, Some(message))
        }
      }
    } else {
      (DispatchOutcome::Skipped, None)
    };
    if let Err(error) = self.store.record_dispatch_result(
      &dispatch.id,
      &DispatchResultOptions {
        now: Some(self.hooks.now()),
        outcome,
        error: run_error,
      },
    ) {
      tracing::warn!(%error, "cron dispatch result not saved");
    }
    drop(running);
    if let Some(end) = end_dispatch {
      end();
    }
    outcome
  }
}

impl<H: AgentCronSchedulerHooks + 'static> AgentCronScheduler<H> {
  async fn schedule_next(&self) {
    let mut timer = self.timer.lock().await;
    if timer.as_ref().is_some_and(|task| !task.is_finished()) {
      self.core.wake.notify_waiters();
      return;
    }
    timer.take();
    let core = Arc::clone(&self.core);
    let handle = tokio::spawn(async move {
      loop {
        let notified = core.wake.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let Some(next) = core.store.next_active_run_at() else {
          if core.stopped.load(Ordering::SeqCst) {
            return;
          }
          notified.await;
          continue;
        };
        let now = core.hooks.now();
        let delay =
          tokio::time::Duration::from_millis(next.saturating_sub(now).clamp(1, MAX_TIMEOUT_MS));
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            () = &mut notified => continue,
        }
        if core.stopped.load(Ordering::SeqCst) {
          return;
        }
        core.run_due_at(core.hooks.now()).await.ok();
      }
    });
    timer.replace(handle);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::cron::store::CreateAgentCronJobInput;
  use crate::cron::{AgentCronJob, ScheduleKind};
  use std::sync::atomic::AtomicUsize;

  struct CountingHooks {
    runs: Arc<AtomicUsize>,
    outcomes: Mutex<Vec<&'static str>>,
  }

  impl AgentCronSchedulerHooks for CountingHooks {
    async fn run_job(&self, _job: &AgentCronJob) -> anyhow::Result<Option<&'static str>> {
      self.runs.fetch_add(1, Ordering::SeqCst);
      let outcome = *self.outcomes.lock().await.last().unwrap_or(&"ran");
      Ok(Some(outcome))
    }
    fn now(&self) -> u64 {
      1_700_000_000_000
    }
  }

  fn input(prompt: &str, schedule_text: &str, now: u64) -> CreateAgentCronJobInput {
    CreateAgentCronJobInput {
      active_session_id: "live-1".to_string(),
      session_id: "session-1".to_string(),
      session_file: "/w/session.jsonl".to_string(),
      cwd: "/w".to_string(),
      prompt: prompt.to_string(),
      schedule_text: schedule_text.to_string(),
      now: Some(now),
      ..Default::default()
    }
  }

  #[tokio::test]
  async fn wake_rearms_a_timer_for_a_job_created_after_start() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Arc::new(AgentCronJobStore::new(dir.path().join("jobs.json")));
    let now = 1_700_000_000_000;
    let runs = Arc::new(AtomicUsize::new(0));
    let hooks = Arc::new(CountingHooks {
      runs: runs.clone(),
      outcomes: Mutex::new(vec!["ran"]),
    });
    let scheduler = AgentCronScheduler::new(store.clone(), hooks);
    scheduler.start().await;
    store
      .create(&input("tick", "in 1m", now - 61_000))
      .expect("create job");
    scheduler.wake().await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while runs.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
      tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
      runs.load(Ordering::SeqCst) >= 1,
      "the woken timer never fired"
    );
    scheduler.stop().await;
  }

  #[tokio::test]
  async fn a_panicking_dispatch_does_not_wedge_the_run_pass() {
    struct PanickingHooks {
      runs: Arc<AtomicUsize>,
      panic_first: AtomicBool,
    }
    impl AgentCronSchedulerHooks for PanickingHooks {
      fn run_job(
        &self,
        _job: &AgentCronJob,
      ) -> impl Future<Output = anyhow::Result<Option<&'static str>>> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        assert!(
          !self.panic_first.swap(false, Ordering::SeqCst),
          "the first dispatch unwinds"
        );
        std::future::ready(Ok(Some("ran")))
      }
      fn now(&self) -> u64 {
        1_700_000_000_000
      }
    }
    let dir = tempfile::TempDir::new().unwrap();
    let store = Arc::new(AgentCronJobStore::new(dir.path().join("jobs.json")));
    let now = 1_700_000_000_000;
    store
      .create(&input("tick", "every 10m", now - 600_000))
      .unwrap();
    let hooks = Arc::new(PanickingHooks {
      runs: Arc::new(AtomicUsize::new(0)),
      panic_first: AtomicBool::new(true),
    });
    let scheduler = Arc::new(AgentCronScheduler::new(Arc::clone(&store), hooks));
    let first = tokio::time::timeout(
      std::time::Duration::from_secs(5),
      tokio::spawn({
        let scheduler = Arc::clone(&scheduler);
        async move { scheduler.run_due().await }
      }),
    )
    .await
    .expect("first pass settles");
    assert!(first.is_err(), "the panicking pass surfaced: {first:?}");
    store
      .create(&input("tock", "every 10m", now - 600_000))
      .expect("second job");
    let ran = tokio::time::timeout(
      std::time::Duration::from_secs(5),
      tokio::spawn({
        let scheduler = Arc::clone(&scheduler);
        async move { scheduler.run_due().await }
      }),
    )
    .await
    .expect("second pass settles")
    .expect("second pass joined")
    .expect("second pass ran");
    assert!(ran > 0, "the wedged flag skipped the second pass: {ran}");
    scheduler.stop().await;
  }

  #[tokio::test]
  async fn a_mutation_wake_during_an_in_flight_pass_does_not_wedge_the_flag() {
    struct BlockingHooks {
      runs: Arc<AtomicUsize>,
      block_first: AtomicBool,
    }
    impl AgentCronSchedulerHooks for BlockingHooks {
      async fn run_job(&self, _job: &AgentCronJob) -> anyhow::Result<Option<&'static str>> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        if self.block_first.swap(false, Ordering::SeqCst) {
          tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        Ok(Some("ran"))
      }
      fn now(&self) -> u64 {
        1_700_000_000_000
      }
    }
    let dir = tempfile::TempDir::new().unwrap();
    let store = Arc::new(AgentCronJobStore::new(dir.path().join("jobs.json")));
    let now = 1_700_000_000_000;
    let hooks = Arc::new(BlockingHooks {
      runs: Arc::new(AtomicUsize::new(0)),
      block_first: AtomicBool::new(true),
    });
    let scheduler = AgentCronScheduler::new(Arc::clone(&store), Arc::clone(&hooks));
    store
      .create(&input("tick", "in 1m", now - 61_000))
      .expect("first job");
    scheduler.start().await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while hooks.runs.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
      tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
      hooks.runs.load(Ordering::SeqCst),
      1,
      "the first fire started"
    );
    store
      .create(&input("tock", "in 1m", now - 61_000))
      .expect("second job");
    scheduler.wake().await;
    scheduler.wake().await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while hooks.runs.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < deadline {
      tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
      hooks.runs.load(Ordering::SeqCst) >= 2,
      "a wedged flag silently skipped every later pass (runs: {})",
      hooks.runs.load(Ordering::SeqCst)
    );
    scheduler.stop().await;
  }

  #[tokio::test]
  async fn the_timer_parks_on_an_empty_store_and_re_arms_on_wake() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Arc::new(AgentCronJobStore::new(dir.path().join("jobs.json")));
    let now = 1_700_000_000_000;
    let runs = Arc::new(AtomicUsize::new(0));
    let hooks = Arc::new(CountingHooks {
      runs: runs.clone(),
      outcomes: Mutex::new(vec!["ran"]),
    });
    let scheduler = AgentCronScheduler::new(store.clone(), hooks);
    scheduler.start().await;
    let job = store
      .create(&input("tick", "every 10m", now))
      .expect("first job");
    store
      .cancel(&job.id, now)
      .unwrap()
      .expect("cancel the only job");
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
    while std::time::Instant::now() < deadline {
      tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    store
      .create(&input("tock", "in 1m", now - 61_000))
      .expect("later job");
    scheduler.wake().await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while runs.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
      tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
      runs.load(Ordering::SeqCst) >= 1,
      "the parked timer never fired the later job"
    );
    scheduler.stop().await;
  }

  #[tokio::test]
  async fn claims_and_runs_due_jobs() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Arc::new(AgentCronJobStore::new(dir.path().join("jobs.json")));
    let now = 1_700_000_000_000;
    store.create(&input("tick", "every 10m", now)).unwrap();
    let runs = Arc::new(AtomicUsize::new(0));
    let hooks = Arc::new(CountingHooks {
      runs: runs.clone(),
      outcomes: Mutex::new(vec!["ran"]),
    });
    let scheduler = AgentCronScheduler::new(store.clone(), hooks);
    scheduler.start().await;
    let ran = scheduler.run_due().await.unwrap();
    assert_eq!(ran, 0);
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    store
      .create(&input("tick2", "in 1m", now - 61_000))
      .unwrap();
    let ran = scheduler.run_due().await.unwrap();
    assert!(ran >= 1);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    scheduler.stop().await;
  }

  #[tokio::test]
  async fn skip_outcomes_are_recorded() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Arc::new(AgentCronJobStore::new(dir.path().join("jobs.json")));
    let now = 1_700_000_000_000;
    store.create(&input("tick", "in 1m", now - 60_000)).unwrap();
    let runs = Arc::new(AtomicUsize::new(0));
    let hooks = Arc::new(CountingHooks {
      runs: runs.clone(),
      outcomes: Mutex::new(vec!["skipped"]),
    });
    let scheduler = AgentCronScheduler::new(store.clone(), hooks);
    scheduler.start().await;
    let ran = scheduler.run_due().await.unwrap();
    assert_eq!(ran, 0);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let jobs = store.list();
    assert_eq!(jobs[0].status, crate::cron::JobStatus::Completed);
    assert!(jobs[0].last_skipped_at.is_some());
    scheduler.stop().await;
  }

  #[tokio::test]
  async fn lane_serializes_same_session_dispatches() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Arc::new(AgentCronJobStore::new(dir.path().join("jobs.json")));
    let now = 1_700_000_000_000;
    store.create(&input("a", "in 1m", now - 60_000)).unwrap();
    store.create(&input("b", "in 1m", now - 60_000)).unwrap();
    let runs = Arc::new(AtomicUsize::new(0));
    let hooks = Arc::new(CountingHooks {
      runs: runs.clone(),
      outcomes: Mutex::new(vec!["ran"]),
    });
    let scheduler = AgentCronScheduler::new(store, hooks);
    scheduler.start().await;
    let ran = scheduler.run_due().await.unwrap();
    assert_eq!(ran, 2);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    scheduler.stop().await;
  }

  #[tokio::test]
  async fn schedule_kind_from_create_is_interval() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = AgentCronJobStore::new(dir.path().join("jobs.json"));
    let now = 1_700_000_000_000;
    let job = store.create(&input("tick", "every 10m", now)).unwrap();
    assert_eq!(job.schedule.kind, ScheduleKind::Interval);
  }

  #[tokio::test]
  async fn consecutive_failures_back_off_the_next_run() {
    const FIRST_PAUSE: u64 = 120_000;
    const SECOND_PAUSE: u64 = 240_000;
    let dir = tempfile::TempDir::new().unwrap();
    let store = Arc::new(AgentCronJobStore::new(dir.path().join("jobs.json")));
    let start = 1_700_000_000_000;
    let job = store.create(&input("tick", "every 1m", start)).unwrap();
    let job_id = job.id.clone();
    let t1 = start + 61_000;
    let hooks = Arc::new(FailingHooks {
      runs: Arc::new(AtomicUsize::new(0)),
      error: std::sync::Mutex::new(Some("model route gone".to_string())),
      now: std::sync::Mutex::new(t1),
    });
    let scheduler = AgentCronScheduler::new(Arc::clone(&store), Arc::clone(&hooks));
    assert_eq!(scheduler.run_due().await.unwrap(), 1);
    let job = store
      .list()
      .into_iter()
      .find(|job| job.id == job_id)
      .expect("job kept");
    assert_eq!(job.last_error.as_deref(), Some("model route gone"));
    assert_eq!(job.run_count, 1);
    assert_eq!(
      crate::cron::parse_iso_millis(job.next_run_at.as_deref().unwrap()),
      Some(t1 + FIRST_PAUSE)
    );
    let t2 = t1 + FIRST_PAUSE + 1;
    *hooks.now.lock().unwrap() = t2;
    assert_eq!(scheduler.run_due().await.unwrap(), 1);
    let job = store
      .list()
      .into_iter()
      .find(|job| job.id == job_id)
      .expect("job kept");
    assert_eq!(
      crate::cron::parse_iso_millis(job.next_run_at.as_deref().unwrap()),
      Some(t2 + SECOND_PAUSE)
    );
    let t3 = t2 + SECOND_PAUSE + 1;
    *hooks.now.lock().unwrap() = t3;
    *hooks.error.lock().unwrap() = None;
    assert_eq!(scheduler.run_due().await.unwrap(), 1);
    let job = store
      .list()
      .into_iter()
      .find(|job| job.id == job_id)
      .expect("job kept");
    assert_eq!(job.last_error, None);
    assert_eq!(
      crate::cron::parse_iso_millis(job.next_run_at.as_deref().unwrap()),
      Some(t3 + 60_000)
    );
    let t4 = t3 + 60_000 + 1;
    *hooks.now.lock().unwrap() = t4;
    *hooks.error.lock().unwrap() = Some("model route gone".to_string());
    assert_eq!(scheduler.run_due().await.unwrap(), 1);
    let job = store
      .list()
      .into_iter()
      .find(|job| job.id == job_id)
      .expect("job kept");
    assert_eq!(
      crate::cron::parse_iso_millis(job.next_run_at.as_deref().unwrap()),
      Some(t4 + FIRST_PAUSE)
    );
  }

  struct FailingHooks {
    runs: Arc<AtomicUsize>,
    error: std::sync::Mutex<Option<String>>,
    now: std::sync::Mutex<u64>,
  }

  impl AgentCronSchedulerHooks for FailingHooks {
    fn run_job(
      &self,
      _job: &AgentCronJob,
    ) -> impl Future<Output = anyhow::Result<Option<&'static str>>> {
      self.runs.fetch_add(1, Ordering::SeqCst);
      let error = self.error.lock().unwrap().clone();
      std::future::ready(match error {
        Some(message) => Err(anyhow::anyhow!(message)),
        None => Ok(None),
      })
    }
    fn now(&self) -> u64 {
      *self.now.lock().unwrap()
    }
  }
}

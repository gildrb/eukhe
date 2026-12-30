use super::*;
use crate::orchestration::cron::store::CreateAgentCronJobInput;
use crate::orchestration::cron::{AgentCronJob, ScheduleKind};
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

/// The re-arm regression behind the dogfood P0 (a heartbeat created
/// after the bind-time arm never fires): starting on an empty store
/// arms no timer (`schedule_next` returns without one), so the
/// mutation's wake — TS `cronScheduler.wake()` — must re-arm and fire
/// the job created afterwards.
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
  // Empty store: the bind-time arm leaves no timer running.
  scheduler.start().await;
  store
    .create(&input("tick", "in 1m", now - 61_000))
    .expect("create job");
  // The mutation's wake re-arms; the timer fires within milliseconds.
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

/// The frozen-heartbeat re-adoption incident's structural guard: a
/// dispatch that panics must not wedge the run-pass re-entrancy flag
/// at `true` — that silently no-ops every later pass while the timer
/// keeps firing (a job rows as active with a stale `nextRunAt` and
/// `runCount` 0 forever, exactly the governance session's frozen
/// `*/2` heartbeat after its supervisor restart re-adoption).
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
  // Created 10m ago on the fixed test clock: due immediately (a
  // job created at `now` would sit 10m out and never dispatch).
  store
    .create(&input("tick", "every 10m", now - 600_000))
    .unwrap();
  let hooks = Arc::new(PanickingHooks {
    runs: Arc::new(AtomicUsize::new(0)),
    panic_first: AtomicBool::new(true),
  });
  let scheduler = Arc::new(AgentCronScheduler::new(Arc::clone(&store), hooks));
  // The first pass panics inside its spawned task (the flag must
  // not stay wedged).
  let first = tokio::time::timeout(
    std::time::Duration::from_secs(5),
    tokio::spawn({
      let scheduler = Arc::clone(&scheduler);
      async move { scheduler.run_due().await }
    }),
  )
  .await
  // The timeout layer unwraps; the panic surfaces as the join
  // error underneath it.
  .expect("first pass settles");
  assert!(first.is_err(), "the panicking pass surfaced: {first:?}");
  // A second job becomes due; the pass must still claim and run it
  // (a wedged flag would silently skip forever).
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

/// THE LIVE INCIDENT'S EXACT SHAPE: a catalog mutation whose wake
/// lands while a fire pass is in-flight must not strand or wedge
/// the schedule. The pre-fix abort canceled the future at its await
/// without running the pass's tail, so the claimed dispatch stayed
/// interrupted and every later pass marked the job skipped instead
/// of retrying (the governance session's beats froze exactly here:
/// the job was re-created from inside a running beat). The live
/// task now consumes the wake at its loop head, and a pass-head
/// recovery un-sticks any interrupted claim.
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
  // The job is created already-due: the timer fires immediately on
  // start. The pass parks inside its first delivery.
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
  // A catalog mutation from inside the running beat: its wake
  // aborts the timer task MID-PASS.
  store
    .create(&input("tock", "in 1m", now - 61_000))
    .expect("second job");
  scheduler.wake().await;
  // The aborted pass's flag must not wedge: a fresh wake re-arms
  // the timer and the second job's due pass must claim and run.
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

/// The timer task parks on an empty store instead of dying: the store
/// emptying mid-life (every job cancelled or completed) must leave a
/// parked timer a later mutation wake re-arms — the mid-life death
/// behind a re-adopted worker whose session never receives a due
/// fire again.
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
  // The store empties mid-life: the only job is cancelled.
  let job = store
    .create(&input("tick", "every 10m", now))
    .expect("first job");
  store
    .cancel(&job.id, now)
    .unwrap()
    .expect("cancel the only job");
  // The parked timer survives the empty era; a later mutation's
  // job + wake must fire.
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
  // Not due yet: nothing runs.
  let ran = scheduler.run_due().await.unwrap();
  assert_eq!(ran, 0);
  assert_eq!(runs.load(Ordering::SeqCst), 0);
  // Due later (hooks.now() is fixed; the job fires every 10m).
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
  // The skip still claimed the job, so zero runs are counted.
  assert_eq!(ran, 0);
  assert_eq!(runs.load(Ordering::SeqCst), 1);
  let jobs = store.list();
  assert_eq!(
    jobs[0].status,
    crate::orchestration::cron::JobStatus::Completed
  );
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

/// The failure backoff: consecutive failed fires stretch the job's
/// next run past its schedule (2m, 4m, ... capped at 1h) and record
/// the error; one good run resets the stretch. Without it, a dead
/// model route re-fires at the job's full cadence forever (the
/// dogfood incident: ~120 fires of a failing every-2m heartbeat).
#[tokio::test]
async fn consecutive_failures_back_off_the_next_run() {
  const FIRST_PAUSE: u64 = 120_000;
  const SECOND_PAUSE: u64 = 240_000;
  let dir = tempfile::TempDir::new().unwrap();
  let store = Arc::new(AgentCronJobStore::new(dir.path().join("jobs.json")));
  let start = 1_700_000_000_000;
  let job = store.create(&input("tick", "every 1m", start)).unwrap();
  let job_id = job.id.clone();
  // First due moment: 60s after creation.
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
    crate::orchestration::cron::parse_iso_millis(job.next_run_at.as_deref().unwrap()),
    Some(t1 + FIRST_PAUSE)
  );
  // Failure 2 (clock advanced past the deferred run): the pause
  // doubles.
  let t2 = t1 + FIRST_PAUSE + 1;
  *hooks.now.lock().unwrap() = t2;
  assert_eq!(scheduler.run_due().await.unwrap(), 1);
  let job = store
    .list()
    .into_iter()
    .find(|job| job.id == job_id)
    .expect("job kept");
  assert_eq!(
    crate::orchestration::cron::parse_iso_millis(job.next_run_at.as_deref().unwrap()),
    Some(t2 + SECOND_PAUSE)
  );
  // A good run clears the streak: the next run goes back to the
  // bare schedule...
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
    crate::orchestration::cron::parse_iso_millis(job.next_run_at.as_deref().unwrap()),
    Some(t3 + 60_000)
  );
  // ...so the failure after it restarts at the base pause.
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
    crate::orchestration::cron::parse_iso_millis(job.next_run_at.as_deref().unwrap()),
    Some(t4 + FIRST_PAUSE)
  );
}

/// Hooks whose runs can fail on demand, over a controllable clock.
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
    std::future::ready(if let Some(message) = error {
      Err(anyhow::anyhow!(message))
    } else {
      Ok(None)
    })
  }
  fn now(&self) -> u64 {
    *self.now.lock().unwrap()
  }
}

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::{Mutex, Notify};

use super::store::{
  AgentCronDispatch, AgentCronJobStore, DispatchOutcome, DispatchResultOptions, RunningDispatch,
};

const MAX_TIMEOUT_MS: u64 = 2_147_483_647;

/// A claimed dispatch paired with its optional settle callback.
type PendingDispatch = (RunningDispatch, Option<Box<dyn FnOnce() + Send>>);

/// Scheduler hooks: how claimed jobs actually run.
pub trait AgentCronSchedulerHooks: Send + Sync {
  /// Run one claimed job; return `Some("skipped")` to record a skip.
  fn run_job(
    &self,
    job: &super::AgentCronJob,
  ) -> impl Future<Output = anyhow::Result<Option<&'static str>>> + Send;
  /// Observe a dispatch being handed to a lane; the returned closure is
  /// invoked when the lane's work settles (even on errors).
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

/// State shared with the timer task.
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

  /// Start the scheduler; recovers interrupted dispatches on first start.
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

  /// Stop the timer loop.
  pub async fn stop(&self) {
    self.core.stopped.store(true, Ordering::SeqCst);
    if let Some(handle) = self.timer.lock().await.take() {
      handle.abort();
    }
  }

  /// Re-evaluate the next wake time immediately.
  pub async fn wake(&self) {
    if self.core.stopped.load(Ordering::SeqCst) {
      return;
    }
    self.core.wake.notify_waiters();
    self.schedule_next().await;
  }

  /// Claim all due jobs and dispatch them. Returns how many ran.
  ///
  /// # Errors
  ///
  /// Returns an error when a cron state lock or write fails.
  pub async fn run_due(&self) -> anyhow::Result<usize> {
    self.core.run_due_at(self.core.hooks.now()).await
  }
}

/// Panic-safe reset for the scheduler's run-pass flag: cleared on drop
/// however the pass unwinds.
struct RunningGuard<'a>(&'a AtomicBool);

impl Drop for RunningGuard<'_> {
  fn drop(&mut self) {
    self.0.store(false, Ordering::SeqCst);
  }
}

impl<H: AgentCronSchedulerHooks + 'static> SchedulerCore<H> {
  /// Run one dispatch pass for jobs due at or before `now`, returning how
  /// many dispatches ran. Returns `Ok(0)` without dispatching when the
  /// scheduler is stopped or another pass is already running.
  ///
  /// # Errors
  ///
  /// Returns an error when a cron state lock or write fails.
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
    // Serialize per-session dispatches: the lane lock queues this run
    // behind any in-flight work for the same session.
    let _guard = lane.lock().await;
    let result = self.run_dispatch(running, end_dispatch).await;
    let mut lanes = self.dispatch_lanes.lock().await;
    lanes.remove(&lane_key);
    result
  }

  /// Run one claimed dispatch and record its result. The running dispatch
  /// drops at the end, after the result is on record.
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
  /// (Re)start the wake timer to the next active run.
  ///
  /// The timer task parks on the wake notify while the store has no
  /// active runs instead of exiting, so a catalog mutation's wake can
  /// always re-arm it (the TS `recomputeScheduledSessionWake` shape:
  /// every recompute arms a fresh timer). An exited task would leave
  /// the notify with no waiter, and later wakes would reach nobody.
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
          // Nothing to fire: park until a mutation re-arms
          // (an explicit stop is the only exit).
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
        // Fire the due batch and reschedule for the following run.
        core.run_due_at(core.hooks.now()).await.ok();
      }
    });
    timer.replace(handle);
  }
}

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;

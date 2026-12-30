use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{watch, Notify};
use tokio::time::Instant;

pub(super) const FOLLOWER_CAP: Duration = Duration::from_secs(20);

pub(super) const LANDING_POLL: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Cohort {
  pub(super) model: String,
  pub(super) cwd: String,
}

enum Phase {
  Leading {
    released: watch::Receiver<()>,
    demand: Arc<Notify>,
  },
  Open,
}

#[derive(Clone, Default)]
pub(super) struct FirstPromptGate {
  cohorts: Arc<Mutex<HashMap<Cohort, Phase>>>,
}

pub(super) enum Turn {
  Lead(Leader),
  Follow(Follower),
  Open,
}

pub(super) struct Leader {
  gate: FirstPromptGate,
  cohort: Cohort,
  demand: Arc<Notify>,
  _release: watch::Sender<()>,
}

pub(super) struct Follower(watch::Receiver<()>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LeaderRead {
  Done,
  Running,
  Idle,
}

impl FirstPromptGate {
  pub(super) fn turn(&self, cohort: Cohort) -> Turn {
    let mut cohorts = self.cohorts.lock().unwrap_or_else(PoisonError::into_inner);
    match cohorts.get(&cohort) {
      Some(Phase::Leading { released, demand }) => {
        demand.notify_waiters();
        Turn::Follow(Follower(released.clone()))
      }
      Some(Phase::Open) => Turn::Open,
      None => {
        let (release, released) = watch::channel(());
        let demand = Arc::new(Notify::new());
        cohorts.insert(
          cohort.clone(),
          Phase::Leading {
            released,
            demand: Arc::clone(&demand),
          },
        );
        Turn::Lead(Leader {
          gate: self.clone(),
          cohort,
          demand,
          _release: release,
        })
      }
    }
  }
}

impl Leader {
  pub(super) async fn watch<F, Fut>(self, mut read: F)
  where
    F: FnMut() -> Fut,
    Fut: Future<Output = LeaderRead>,
  {
    let until = Instant::now() + FOLLOWER_CAP;
    let mut idle = false;
    loop {
      match read().await {
        LeaderRead::Done => break,
        LeaderRead::Idle if idle => break,
        LeaderRead::Idle => idle = true,
        LeaderRead::Running => idle = false,
      }
      if Instant::now() + LANDING_POLL >= until {
        break;
      }
      tokio::select! {
        () = tokio::time::sleep(LANDING_POLL) => {}
        () = self.demand.notified(), if !idle => {}
      }
    }
  }
}

impl Drop for Leader {
  fn drop(&mut self) {
    self
      .gate
      .cohorts
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(self.cohort.clone(), Phase::Open);
  }
}

impl Follower {
  pub(super) async fn wait(mut self, deadline: Instant) {
    let until = deadline.min(Instant::now() + FOLLOWER_CAP);
    let _released = tokio::time::timeout_at(until, self.0.changed()).await;
  }
}

#[cfg(test)]
#[path = "first_prompt_tests.rs"]
mod tests;

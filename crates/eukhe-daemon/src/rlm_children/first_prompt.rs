use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

/// The longest a follower waits for its leader, and the longest the
/// leader's landing is watched.
pub(super) const FOLLOWER_CAP: Duration = Duration::from_secs(20);

/// How often the leader's landing watch reads it.
pub(super) const LANDING_POLL: Duration = Duration::from_millis(200);

/// Children whose first requests share a prompt-cache prefix.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Cohort {
  /// The child model (`provider/id`).
  pub(super) model: String,
  /// The child's working directory.
  pub(super) cwd: String,
}

/// Where a cohort's first prompts stand.
enum Phase {
  /// The leader was prompted and its first response has not landed:
  /// a follower waits until the leader's sender drops.
  Leading(watch::Receiver<()>),
  /// The leader landed or was released: prompts go at once.
  Open,
}

/// The cohorts of one host process.
#[derive(Clone, Default)]
pub(super) struct FirstPromptGate {
  cohorts: Arc<Mutex<HashMap<Cohort, Phase>>>,
}

/// A first prompt's turn in its cohort.
pub(super) enum Turn {
  /// The first of its cohort: prompt at once, then watch the landing.
  Lead(Leader),
  /// The leader's first response is still out: wait, then prompt.
  Follow(Follower),
  /// The cohort's leader landed (or was released): prompt at once.
  Open,
}

/// A cohort's leader. Dropping it (its landing watch ended, or its prompt
/// failed) opens the cohort and releases its followers.
pub(super) struct Leader {
  gate: FirstPromptGate,
  cohort: Cohort,
  /// Dropped after the cohort opens: its followers' `changed` then ends.
  _release: watch::Sender<()>,
}

/// A follower waiting for its leader.
pub(super) struct Follower(watch::Receiver<()>);

/// One read of the leader during its landing watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LeaderRead {
  /// Its first response landed (usage in its stats), or it cannot be
  /// read: its followers go.
  Done,
  /// Its run is in flight without a response yet.
  Running,
  /// Nothing in flight and no response. Twice in a row: it settled
  /// without one (once can precede the start of the admitted run).
  Idle,
}

impl FirstPromptGate {
  /// The turn of a first prompt of `cohort`.
  pub(super) fn turn(&self, cohort: Cohort) -> Turn {
    let mut cohorts = self.cohorts.lock().unwrap_or_else(PoisonError::into_inner);
    match cohorts.get(&cohort) {
      Some(Phase::Leading(released)) => Turn::Follow(Follower(released.clone())),
      Some(Phase::Open) => Turn::Open,
      None => {
        let (release, released) = watch::channel(());
        cohorts.insert(cohort.clone(), Phase::Leading(released));
        Turn::Lead(Leader {
          gate: self.clone(),
          cohort,
          _release: release,
        })
      }
    }
  }
}

impl Leader {
  /// Read the prompted leader every [`LANDING_POLL`] until its first
  /// response landed, it settled without one, or [`FOLLOWER_CAP`]
  /// passed; then the cohort opens.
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
      tokio::time::sleep(LANDING_POLL).await;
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
  /// Wait until the leader is done (landed, or released), at most
  /// [`FOLLOWER_CAP`] and never past `deadline` (the prompt's budget).
  pub(super) async fn wait(mut self, deadline: Instant) {
    let until = deadline.min(Instant::now() + FOLLOWER_CAP);
    // Every outcome lets the follower go: `changed` ends in an error
    // once the leader's sender dropped, and the timeout is the cap.
    let _released = tokio::time::timeout_at(until, self.0.changed()).await;
  }
}

#[cfg(test)]
#[path = "first_prompt_tests.rs"]
mod tests;

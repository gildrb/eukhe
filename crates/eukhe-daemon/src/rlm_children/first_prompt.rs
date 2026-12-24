use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

pub(super) const FOLLOWER_CAP: Duration = Duration::from_secs(20);

pub(super) const LANDING_POLL: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Cohort {
  pub(super) model: String,
  pub(super) cwd: String,
}

enum Phase {
  Leading(watch::Receiver<()>),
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
  pub(super) async fn wait(mut self, deadline: Instant) {
    let until = deadline.min(Instant::now() + FOLLOWER_CAP);
    let _released = tokio::time::timeout_at(until, self.0.changed()).await;
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn cohort(model: &str) -> Cohort {
    Cohort {
      model: model.to_owned(),
      cwd: "/work".to_owned(),
    }
  }

  fn kind(turn: &Turn) -> &'static str {
    match turn {
      Turn::Lead(_) => "lead",
      Turn::Follow(_) => "follow",
      Turn::Open => "open",
    }
  }

  #[tokio::test(start_paused = true)]
  async fn the_leader_landing_releases_its_followers() {
    let gate = FirstPromptGate::default();
    let leader = gate.turn(cohort("a/one"));
    let follower = gate.turn(cohort("a/one"));
    let other = gate.turn(cohort("b/two"));
    let kinds = [kind(&leader), kind(&follower), kind(&other)];
    let (Turn::Lead(leader), Turn::Follow(follower)) = (leader, follower) else {
      panic!("a leader and a follower: {kinds:?}");
    };
    let start = Instant::now();
    let mut reads = [LeaderRead::Running, LeaderRead::Idle, LeaderRead::Done].into_iter();
    let ((), waited) = tokio::join!(
      leader.watch(move || std::future::ready(reads.next().expect("a read"))),
      async {
        follower.wait(start + Duration::from_secs(60)).await;
        start.elapsed()
      }
    );
    assert_eq!(
      (kinds, waited, kind(&gate.turn(cohort("a/one")))),
      (["lead", "follow", "lead"], LANDING_POLL * 2, "open")
    );
  }

  #[tokio::test(start_paused = true)]
  async fn a_follower_goes_at_the_cap_or_its_deadline() {
    let gate = FirstPromptGate::default();
    let _leader = gate.turn(cohort("a/one"));
    let mut waited = Vec::new();
    for deadline in [Duration::from_secs(60), Duration::from_secs(5)] {
      let Turn::Follow(follower) = gate.turn(cohort("a/one")) else {
        panic!("a follower");
      };
      let start = Instant::now();
      follower.wait(start + deadline).await;
      waited.push(start.elapsed());
    }
    assert_eq!(waited, vec![FOLLOWER_CAP, Duration::from_secs(5)]);
  }

  #[tokio::test(start_paused = true)]
  async fn a_settled_or_failed_leader_releases_its_followers() {
    let gate = FirstPromptGate::default();
    let Turn::Lead(leader) = gate.turn(cohort("a/one")) else {
      panic!("a leader");
    };
    let start = Instant::now();
    let mut reads = [
      LeaderRead::Idle,
      LeaderRead::Running,
      LeaderRead::Idle,
      LeaderRead::Idle,
    ]
    .into_iter();
    leader
      .watch(move || std::future::ready(reads.next().expect("a read")))
      .await;
    let settled = (start.elapsed(), kind(&gate.turn(cohort("a/one"))));

    let Turn::Lead(leader) = gate.turn(cohort("b/two")) else {
      panic!("a leader");
    };
    let Turn::Follow(follower) = gate.turn(cohort("b/two")) else {
      panic!("a follower");
    };
    let start = Instant::now();
    drop(leader);
    follower.wait(start + Duration::from_secs(60)).await;
    assert_eq!(
      (settled, start.elapsed(), kind(&gate.turn(cohort("b/two")))),
      ((LANDING_POLL * 3, "open"), Duration::ZERO, "open")
    );
  }
}
